//! Settings › Remote access, its Terminal parts: each device's switch, setting one up with a QR
//! code and the request scanned from it, the networks terminals work from, and the history. What
//! they show is `terminal_access`'s, which follows This Mac's host; the code is held here only,
//! while it is shown.
use super::remote_access::{PhoneQr, Run, secret_qr, steps, time_left};
use super::*;
use crate::device_name::ShownName;
use crate::standing::Standing;
use crate::terminal_words::{self, AllowFailed, Asks, Column, HistoryRow};
use gpui_component::{
    button::{Button, ButtonVariants},
    switch::Switch,
};
use std::collections::{HashMap, HashSet};

/// How far the host's two readings of one code's end may be apart, in milliseconds.
const SAME_CODE_MS: i64 = 1000;
/// The history's rows before Show all.
const ROWS: usize = 20;

pub(super) const EXPLANATION: &str = "Terminal lets a device type into a shell here directly, as you, after Face ID on the device. Switching it off forgets the device's key, so it must be set up again. Switching Terminal off, changing to View only or Remove ends its open terminals at once.";

#[derive(Default)]
pub(super) struct TerminalForm {
    /// The code shown and the device it is for. Never logged, copied or kept.
    qr: Option<(String, PhoneQr)>,
    /// The device whose code this page stopped showing, and when that code ends, until the host
    /// is asked to close it.
    unseen: Option<(String, i64)>,
    /// The device whose code is on its way.
    opening: Option<String>,
    /// The key of the request each device's card shows. Allow names this one, whatever has come
    /// since.
    shown: HashMap<String, String>,
    /// The device whose request is being answered.
    answering: Option<String>,
    /// Where each Allow has stood.
    pub(super) standing: Standing,
    /// The devices whose code was closed since remote access went off.
    closed_off: HashSet<String>,
    error: Option<String>,
    /// The network being typed.
    adding: Option<Entity<InputState>>,
    network_error: Option<String>,
    whole_history: bool,
}

/// What a device's setup card shows.
#[derive(Debug, PartialEq, Eq)]
enum Card<'a> {
    Code,
    /// A code no one here can show, such as one from before the app started again.
    CodeElsewhere,
    Request(&'a TerminalRequest),
    /// Another request took the place of the one the human was looking at.
    Replaced(&'a TerminalRequest),
}

/// The card of `setup`, with the code and the request this page has shown for its device.
fn card_of<'a>(
    setup: &'a TerminalSetup,
    code_expires_at: Option<i64>,
    shown: Option<&String>,
    now: i64,
) -> Option<Card<'a>> {
    if let Some(request) = &setup.request {
        return Some(match shown {
            Some(key) if *key != request.key_id => Card::Replaced(request),
            _ => Card::Request(request),
        });
    }
    if setup.expires_at <= now {
        return None;
    }
    let same = |at: i64| (at - setup.expires_at).abs() <= SAME_CODE_MS;
    Some(match code_expires_at.is_some_and(same) {
        true => Card::Code,
        false => Card::CodeElsewhere,
    })
}

/// Remembers which request each device's card shows, and forgets those no longer waiting. One
/// that takes another's place is not shown until the human asks for it.
fn keep_shown(shown: &mut HashMap<String, String>, devices: &[TerminalAccessDevice]) {
    let waiting = |id: &str| {
        let device = devices.iter().find(|device| device.device_id == id)?;
        device.setup.as_ref()?.request.as_ref()
    };
    shown.retain(|id, _| waiting(id).is_some());
    for device in devices {
        if let Some(request) = waiting(&device.device_id) {
            shown
                .entry(device.device_id.clone())
                .or_insert_with(|| request.key_id.clone());
        }
    }
}

impl TerminalForm {
    fn code_for(&self, device: &str) -> Option<&PhoneQr> {
        (self.qr.as_ref())
            .filter(|(id, _)| id == device)
            .map(|(_, qr)| qr)
    }
}

fn setup_steps<'a>(host: &'a str, left: &'a str) -> [Vec<Run<'a>>; 3] {
    [
        vec![
            ("On the iPhone, open ", false),
            (host, false),
            ("'s settings and tap ", false),
            ("Set up Terminal", true),
            (", then ", false),
            ("Scan", true),
            (".", false),
        ],
        vec![
            (
                "Point it at this code, from this screen or through Screen Sharing on another device. It works once: ",
                false,
            ),
            (left, false),
            (".", false),
        ],
        vec![(
            "Read what the iPhone says, then come back here. Nothing is allowed until you do.",
            false,
        )],
    ]
}

/// The question a request asks, in hint text with its condition in bold.
fn question(request: &TerminalRequest, host: &str, shown_at: i64, p: Palette) -> Div {
    let says = format!("Allow only if it says “{host} has this iPhone's key”.");
    let rest = format!(
        " If it says the code was already used, or says nothing, choose Decline: someone else may have used it first. This request came from {}, {} after the code appeared. Allow gives this device a shell on this Mac, as you, from the networks listed below, after Face ID on the device.",
        request.address,
        terminal_words::spelled(request.asked_at - shown_at),
    );
    let start = "Look at the iPhone. ";
    let bold = HighlightStyle {
        font_weight: Some(FontWeight::SEMIBOLD),
        color: Some(p.text),
        ..Default::default()
    };
    let range = start.len()..start.len() + says.len();
    let text = StyledText::new(format!("{start}{says}{rest}"));
    div()
        .text_size(px(font::SMALL))
        .line_height(relative(1.5))
        .text_color(p.subtle)
        .child(text.with_highlights([(range, bold)]))
}

fn warning(text: impl Into<SharedString>, p: Palette) -> Div {
    hint(text, p).text_color(p.yellow)
}

/// What the main window's snapshot notes as not saved. Settings shows This Mac's Terminal only
/// while the main window shows This Mac.
fn main_window_notes(cx: &App) -> Vec<String> {
    let workspace = (cx.try_global::<MainWindow>())
        .and_then(|main| main.0.clone())
        .and_then(|(_, workspace)| workspace.upgrade());
    let Some(workspace) = workspace else {
        return vec![];
    };
    let notes = workspace.read(cx).shared.workspace_notes();
    (notes.iter())
        .filter_map(|note| match note {
            WorkspaceNote::Terminal(note) => Some(note),
            _ => None,
        })
        .filter(|note| note.kind == TerminalChangeKind::NotSaved)
        .map(terminal_words::not_saved)
        .collect()
}

/// The keys this Mac did not allow whose device's id, as the store says it, `is_of` picks.
fn not_allowed_keys(cx: &App, is_of: impl Fn(Option<&String>) -> bool) -> Vec<TerminalNotAllowed> {
    let found = terminal_access::access(cx).map_or(&[][..], |access| &access.not_allowed);
    (found.iter())
        .filter(|found| found.network.is_none() && is_of(found.device_id.as_ref()))
        .cloned()
        .collect()
}

/// A button of one device's card. Two buttons with one id take each other's clicks.
fn device_button(id: &str, device: &str) -> gpui_component::button::Button {
    let id = format!("{id}-{device}");
    button(SharedString::from(id.clone())).debug_selector(move || id)
}

/// A card's title with the start of its device's id, which a long name does not push out.
fn device_title(icon_name: &'static str, text: String, device: &ShownName, p: Palette) -> Div {
    title(icon_name, text, p).child(device.id_label(p))
}

fn setup_title(device: &ShownName) -> String {
    format!("Set up Terminal for {}", device.name)
}

fn shown_name(device: &TerminalAccessDevice) -> ShownName {
    ShownName::of(&device.name, &device.device_id)
}

fn title(icon_name: &'static str, text: String, p: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            icon(icon_name)
                .size(px(18.))
                .flex_none()
                .text_color(p.accent),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text),
        )
}

impl Settings {
    /// What is held of the terminals changed.
    pub(super) fn terminals_changed(&mut self, cx: &mut Context<Self>) {
        let devices = terminal_access::access(cx).map(|access| access.devices.clone());
        // Out of reach, no card is drawn, but the human may still be about to answer the one
        // they saw.
        if let Some(devices) = &devices {
            keep_shown(&mut self.terminal.shown, devices);
        }
        let in_reach = devices.is_some();
        let devices = devices.unwrap_or_default();
        let of = |id: &str| {
            let device = devices.iter().find(|device| device.device_id == id)?;
            device.setup.as_ref()
        };
        let form = &mut self.terminal;
        let keeps = form.qr.as_ref().is_some_and(|(id, qr)| {
            of(id).is_some_and(|setup| {
                card_of(setup, Some(qr.expires_at), None, ui::now()) == Some(Card::Code)
            })
        });
        if !keeps && let Some((device, qr)) = form.qr.take() {
            form.unseen = Some((device, qr.expires_at));
        }
        // Once the host is in reach again, a code no longer shown, such as for a connection that
        // was lost, stops working. One that a request was scanned from goes on waiting.
        if in_reach
            && let Some((device, expires_at)) = form.unseen.take()
            && of(&device).is_some_and(|setup| {
                card_of(setup, Some(expires_at), None, ui::now()) == Some(Card::Code)
            })
        {
            terminal_access::ask_access(ask::terminal_enroll_close(device), cx, |_, _| {});
        }
        self.close_codes_while_off(cx);
        cx.notify();
    }

    /// Counts a shown code down, and drops it at its end. Called once a second.
    pub(super) fn tick_terminal(&mut self, cx: &mut Context<Self>) {
        let over = |(_, qr): &(String, PhoneQr)| qr.expires_at <= ui::now();
        if self.terminal.qr.as_ref().is_some_and(over) {
            self.terminal.qr = None;
        }
        let setting_up = terminal_access::access(cx)
            .is_some_and(|access| access.devices.iter().any(|device| device.setup.is_some()));
        if setting_up && self.driving.remote.is_none() {
            cx.notify();
            if self.host_refuses_yet(cx) {
                terminal_access::refresh(cx);
            }
        }
    }

    /// Whether the host's last answer still refuses to allow a request that waits.
    fn host_refuses_yet(&self, cx: &App) -> bool {
        let devices = terminal_access::access(cx).map_or(&[][..], |access| &access.devices);
        (devices.iter())
            .filter_map(|device| device.setup.as_ref()?.request.as_ref())
            .any(|request| matches!(terminal_access::asks(request, cx), Asks::Waiting(_)))
    }

    fn remote_is_off(&self) -> bool {
        self.remote.as_ref().is_some_and(|remote| !remote.enabled)
    }

    /// With remote access off no device can scan a code or be allowed: every code and request is
    /// closed at the host, once each, and one on its way as it comes. The page drops what the
    /// host no longer has.
    fn close_codes_while_off(&mut self, cx: &mut Context<Self>) {
        if !self.remote_is_off() {
            self.terminal.closed_off.clear();
            return;
        }
        let devices = terminal_access::access(cx).map_or(&[][..], |access| &access.devices);
        let set_up = (devices.iter())
            .filter(|device| device.setup.is_some())
            .map(|device| device.device_id.clone());
        for device in set_up.collect::<Vec<_>>() {
            if self.terminal.closed_off.insert(device.clone()) {
                terminal_access::ask_access(ask::terminal_enroll_close(device), cx, |_, _| {});
            }
        }
    }

    /// A code nobody can see stops working, one still opening included: the host takes commands
    /// in the order they were sent. A request scanned from one goes on waiting.
    pub(super) fn close_unseen_code(&mut self, cx: &mut App) {
        let form = &mut self.terminal;
        let shown = form.qr.take().map(|(device, _)| device);
        for device in shown.into_iter().chain(form.opening.take()) {
            if !form.shown.contains_key(&device) {
                terminal_access::ask_access(ask::terminal_enroll_close(device), cx, |_, _| {});
            }
        }
    }

    fn open_code(&mut self, device: String, cx: &mut Context<Self>) {
        self.close_unseen_code(cx);
        let opened = match terminal_access::send(ask::terminal_enroll_open(device.clone()), cx) {
            Ok(opened) => opened,
            Err(error) => {
                self.terminal.error = Some(error);
                cx.notify();
                return;
            }
        };
        let form = &mut self.terminal;
        form.error = None;
        form.shown.remove(&device);
        form.opening = Some(device.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            let _ = this.update(cx, |view, cx| {
                // Settings may have turned to another host or device meanwhile, and the code was
                // closed.
                if view.terminal.opening.as_ref() != Some(&device) {
                    return;
                }
                let qr = opened.and_then(|qr| PhoneQr::new(&qr.payload, qr.expires_at));
                match qr {
                    Ok(qr) => view.show_code(device, qr, cx),
                    Err(error) => {
                        view.terminal.opening = None;
                        view.terminal.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Shows the code once the host's answer holds it too, so it is never drawn without its
    /// state.
    fn show_code(&mut self, device: String, qr: PhoneQr, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        terminal_access::ask_access(ask::terminal_access(), cx, move |result, cx| {
            let _ = this.update(cx, |view, cx| {
                if view.terminal.opening.as_ref() != Some(&device) {
                    return;
                }
                view.terminal.opening = None;
                match result {
                    Ok(()) => view.terminal.qr = Some((device, qr)),
                    Err(error) => view.terminal.error = Some(error),
                }
                view.terminals_changed(cx);
            });
        });
    }

    /// Sends a change and shows what the host says of it, if it failed. One that was not saved
    /// holds all the same, so what is shown is read again.
    fn change_terminal(&mut self, ask: Ask<TerminalAccess>, cx: &mut Context<Self>) {
        self.terminal.error = None;
        let this = cx.weak_entity();
        cx.notify();
        terminal_access::ask_access(ask, cx, move |result, cx| {
            if result.is_err() {
                terminal_access::refresh(cx);
            }
            let _ = this.update(cx, |view, cx| {
                view.terminal.error = result.err();
                cx.notify();
            });
        });
    }

    /// Allows or declines the request the card shows, by its full key id. The host refuses one
    /// that is no longer waiting, and the card says so.
    fn answer_request(&mut self, device: &str, allow: bool, key: &str, cx: &mut Context<Self>) {
        if self.terminal.answering.is_some() {
            return;
        }
        let (device, key) = (device.to_owned(), key.to_owned());
        let ask = match allow {
            true => {
                terminal_access::ask_to_notify();
                ask::terminal_allow(device.clone(), key.clone())
            }
            false => ask::terminal_decline(device.clone(), key.clone()),
        };
        self.terminal.error = None;
        self.terminal.answering = Some(device.clone());
        cx.notify();
        let this = cx.weak_entity();
        let drops = terminal_access::drops(cx);
        terminal_access::ask_access(ask, cx, move |result, cx| {
            let _ = this.update(cx, |view, cx| match result {
                Err(error) if allow => {
                    let lost = terminal_access::drops(cx) != drops;
                    view.allow_failed(device, key, error, lost, cx);
                }
                result => {
                    view.terminal.answering = None;
                    view.terminal.error = result.err();
                    cx.notify();
                }
            });
        });
    }

    /// Says what the access shows of the key once Allow of it has failed. A reply that was `lost`
    /// may have been to an Allow the host has done, and is not known of until it answers again.
    fn allow_failed(
        &mut self,
        device: String,
        key: String,
        error: String,
        lost: bool,
        cx: &mut Context<Self>,
    ) {
        if lost {
            self.terminal.error = Some(AllowFailed::Unknown.text(&error));
        }
        cx.notify();
        let read = terminal_access::send(ask::terminal_access(), cx);
        cx.spawn(async move |this, cx| {
            let read = match read {
                Ok(read) => read.await,
                Err(error) => Err(error),
            };
            let found = match read {
                Ok(access) => {
                    let listed = |listed: &TerminalAccessDevice| {
                        listed.device_id == device && listed.key_id.as_ref() == Some(&key)
                    };
                    // A key listed though the host answered was in force before.
                    match (lost, access.devices.iter().any(listed)) {
                        (false, _) => AllowFailed::Refused,
                        (true, true) => AllowFailed::Allowed,
                        (true, false) => AllowFailed::NotListed,
                    }
                }
                Err(_) => AllowFailed::Unknown,
            };
            let _ = this.update(cx, |view, cx| {
                view.terminal.answering = None;
                view.terminal.error = Some(found.text(&error));
                terminal_access::refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn set_network(&mut self, network: String, allowed: bool, cx: &mut Context<Self>) {
        self.terminal.network_error = None;
        let this = cx.weak_entity();
        cx.notify();
        let ask = ask::terminal_set_network(network, allowed);
        terminal_access::ask_access(ask, cx, move |result, cx| {
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(()) if allowed => view.terminal.adding = None,
                    Ok(()) => {}
                    Err(error) => view.terminal.network_error = Some(error),
                }
                cx.notify();
            });
        });
    }

    /// A device's cell in the paired devices' Terminal column.
    pub(super) fn terminal_cell(
        &self,
        device: &PairedDevice,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let column = Column::of(terminal_access::access(cx), &device.id, device.level);
        let id = device.id.clone();
        let switch = Switch::new(SharedString::from(format!("terminal-{id}")))
            .small()
            .checked(matches!(column, Column::On { .. }))
            // Only Set up Terminal turns it on, so a click on it can only turn it off.
            .disabled(!matches!(column, Column::On { .. }))
            .on_click(cx.listener({
                let id = id.clone();
                move |view, _: &bool, _, cx| {
                    view.change_terminal(ask::terminal_disable(id.clone()), cx)
                }
            }));
        let set_up = match column {
            Column::NotSetUp => Some("Set up Terminal"),
            Column::On { .. } => Some("Set up again"),
            Column::NeedsControl | Column::Unknown => None,
        };
        let set_up = set_up.filter(|_| terminal_access::on(cx)).map(|label| {
            button(SharedString::from(format!("set-up-terminal-{id}")))
                .ghost()
                .xsmall()
                .label(label)
                .disabled(self.terminal.opening.is_some() || self.remote_is_off())
                .debug_selector({
                    let name = format!("set-up-terminal-{id}");
                    move || name
                })
                .on_click(cx.listener(move |view, _, _, cx| view.open_code(id.clone(), cx)))
        });
        let name = format!("terminal-cell-{}", device.id);
        let not_allowed = not_allowed_keys(cx, |id| id == Some(&device.id));
        if !not_allowed.is_empty() && !matches!(column, Column::On { .. }) {
            // There is no switch for a key this Mac did not allow.
            return self
                .not_allowed_keys(&not_allowed, p, cx)
                .debug_selector(move || name);
        }
        div()
            .debug_selector(move || name)
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(column != Column::Unknown, |cell| cell.child(switch))
                    .child(hint(column.caption().to_owned(), p).text_size(px(font::CAPTION))),
            )
            .children(set_up.map(|button| div().ml(px(-6.)).child(button)))
            .when(!not_allowed.is_empty(), |cell| {
                cell.child(self.not_allowed_keys(&not_allowed, p, cx))
            })
    }

    /// Keys the store holds that this Mac did not allow, in their device's cell.
    fn not_allowed_keys(
        &self,
        keys: &[TerminalNotAllowed],
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows = keys.iter().map(|key| {
            div()
                .flex()
                .flex_col()
                .items_start()
                .child(
                    hint("Key not allowed on this Mac", p)
                        .text_size(px(font::CAPTION))
                        .text_color(p.red),
                )
                .child(self.remove_not_allowed(&key.id, cx))
        });
        div().flex().flex_col().gap_1().children(rows)
    }

    fn remove_not_allowed(
        &self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> gpui_component::button::Button {
        let (id, name) = (id.to_owned(), format!("remove-not-allowed-{id}"));
        button(SharedString::from(name.clone()))
            .danger()
            .xsmall()
            .label("Remove")
            .debug_selector(move || name)
            .on_click(cx.listener(move |view, _, _, cx| {
                view.change_terminal(ask::terminal_remove_not_allowed(id.clone()), cx)
            }))
    }

    /// Keys this Mac did not allow for devices that are not paired, which have no row.
    pub(super) fn unpaired_keys(
        &self,
        paired: &[PairedDevice],
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let keys = not_allowed_keys(cx, |id| !paired.iter().any(|device| Some(&device.id) == id));
        let rows = keys.iter().map(|key| {
            let name = key.device_name.as_deref().unwrap_or_default();
            let device = ShownName::of(name, key.short_id.as_deref().unwrap_or_default());
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(device.label(p))
                .child(
                    hint(
                        "Not paired. Key not allowed on this Mac: it does nothing",
                        p,
                    )
                    .flex_1()
                    .text_color(p.red),
                )
                .child(self.remove_not_allowed(&key.id, cx))
        });
        rows.collect()
    }

    /// The cards of the codes shown and the requests that wait.
    pub(super) fn terminal_setup_cards(
        &self,
        host: &str,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        self.terminal.standing.next_frame();
        let access = terminal_access::access(cx).filter(|_| !self.remote_is_off());
        let Some(access) = access.cloned() else {
            return vec![];
        };
        let cards = access.devices.iter().filter_map(|device| {
            let setup = device.setup.as_ref()?;
            let code = self.terminal.code_for(&device.device_id);
            let shown = self.terminal.shown.get(&device.device_id);
            let expires_at = code.map(|qr| qr.expires_at);
            let card = match card_of(setup, expires_at, shown, ui::now())? {
                Card::Code => self.code_card(device, code?, host, p, cx),
                Card::CodeElsewhere if self.terminal.opening.is_some() => return None,
                Card::CodeElsewhere => self.unshown_code_card(device, p, cx),
                Card::Request(request) => {
                    self.request_card(device, setup, request, &access.networks, host, p, cx)
                }
                Card::Replaced(request) => self.replaced_card(device, request, p, cx),
            };
            Some(card.border_color(p.accent.opacity(edge::BOX)))
        });
        cards.collect()
    }

    fn cancel_code(
        &self,
        device: &TerminalAccessDevice,
        cx: &mut Context<Self>,
    ) -> gpui_component::button::Button {
        let id = device.device_id.clone();
        device_button("cancel-terminal", &id)
            .label("Cancel")
            .on_click(cx.listener(move |view, _, _, cx| {
                view.terminal.qr = None;
                view.change_terminal(ask::terminal_enroll_close(id.clone()), cx);
            }))
    }

    fn code_card(
        &self,
        device: &TerminalAccessDevice,
        qr: &PhoneQr,
        host: &str,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = shown_name(device);
        let left = time_left(qr.expires_at, ui::now());
        let code = secret_qr(qr, p);
        card(p)
            .debug_selector(|| "terminal-code".into())
            .child(
                device_title("terminal", setup_title(&name), &name, p)
                    .child(self.cancel_code(device, cx)),
            )
            .child(
                div().flex().items_start().gap_4().child(code).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(steps(&setup_steps(host, &left), p))
                        .child(hint(
                            format!("A phone can't scan its own screen: if this phone shows {host}, show it on another device."),
                            p,
                        )),
                ),
            )
    }

    fn unshown_code_card(
        &self,
        device: &TerminalAccessDevice,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = shown_name(device);
        let id = device.device_id.clone();
        card(p)
            .child(
                device_title("terminal", setup_title(&name), &name, p)
                    .children(terminal_access::on(cx).then(|| {
                        device_button("new-terminal-code", &id)
                            .label("Show a new code")
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.open_code(id.clone(), cx)),
                            )
                    }))
                    .child(self.cancel_code(device, cx)),
            )
            .child(hint(
                "A code was made for this device, and this window can no longer show it.",
                p,
            ))
    }

    #[allow(clippy::too_many_arguments)]
    fn request_card(
        &self,
        device: &TerminalAccessDevice,
        setup: &TerminalSetup,
        request: &TerminalRequest,
        networks: &[String],
        host: &str,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = shown_name(device);
        let asks = terminal_access::asks(request, cx);
        let answering = self.terminal.answering.is_some();
        // Without terminals the request can only be cleared.
        let on = terminal_access::on(cx);
        let allow = asks.allow().filter(|_| on).map(|(label, enabled)| {
            let (device, key) = (device.device_id.clone(), request.key_id.clone());
            let shown = move |allow: Button| match enabled {
                true => allow.label(label).disabled(answering).primary(),
                false => allow.label(label).disabled(true),
            };
            self.standing_allow(
                format!("allow-terminal-{device}"),
                format!("{device} {key}"),
                |view| &view.terminal.standing,
                shown,
                move |view, cx| view.answer_request(&device, true, &key, cx),
                cx,
            )
        });
        let (device_id, key) = (device.device_id.clone(), request.key_id.clone());
        let decline = device_button("decline-terminal", &device_id)
            .label("Decline")
            .disabled(answering)
            .on_click(
                cx.listener(move |view, _, _, cx| view.answer_request(&device_id, false, &key, cx)),
            );
        let decline = match allow {
            Some(_) => decline,
            None => decline.primary(),
        };
        let card = card(p).debug_selector(|| "terminal-request".into()).child(
            device_title("phone", format!("{} scanned the code", name.name), &name, p)
                .child(hint(terminal_words::short_key(&request.key_id), p)),
        );
        let offered = terminal_words::networks_to_offer(&request.address, networks);
        let card = match (asks, asks.instead()) {
            _ if !on => card,
            (Asks::Decline, Some(text)) => card.child(warning(text, p)),
            (_, Some(text)) => card.child(hint(text, p)),
            (_, None) => card
                .child(
                    question(request, host, setup.shown_at, p)
                        .debug_selector(|| "terminal-question".into()),
                )
                .when(!offered.is_empty(), |card| {
                    card.child(self.network_offer(device, &request.address, offered, p, cx))
                }),
        };
        let answers = div().flex().justify_end().gap_2();
        card.child(answers.child(decline).children(allow))
    }

    /// Offers the request's network. Allowing the device does not add it, and each button adds
    /// exactly what it says.
    fn network_offer(
        &self,
        device: &TerminalAccessDevice,
        address: &str,
        offered: Vec<String>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let own = (offered.iter()).find_map(|network| terminal_words::network_warning(network));
        let buttons = offered.into_iter().map(|network| {
            device_button(&format!("offer-{network}"), &device.device_id)
                .outline()
                .xsmall()
                .label(format!("Add {network}"))
                .on_click(
                    cx.listener(move |view, _, _, cx| view.set_network(network.clone(), true, cx)),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(warning(
                format!("Terminal does not work from {address} yet: no network listed below holds it. Adding one is separate from Allow."),
                p,
            ))
            .children(own.map(|text| warning(text, p)))
            .child(div().flex().gap_2().children(buttons))
    }

    fn replaced_card(
        &self,
        device: &TerminalAccessDevice,
        request: &TerminalRequest,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = shown_name(device);
        let (id, key) = (device.device_id.clone(), request.key_id.clone());
        let (decline_id, decline_key) = (id.clone(), key.clone());
        card(p)
            .debug_selector(|| "terminal-replaced".into())
            .child(device_title(
                "phone",
                format!("{}'s request changed", name.name),
                &name,
                p,
            ))
            .child(warning(
                "Another request took the place of the one you were looking at. Nothing was allowed.",
                p,
            ))
            .child(
                // At the left, so a click meant for Allow, at the right, lands on nothing.
                div()
                    .flex()
                    .gap_2()
                    .child(
                        device_button("decline-replaced", &id)
                            .label("Decline")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.answer_request(&decline_id, false, &decline_key, cx)
                            })),
                    )
                    .child(
                        device_button("show-replaced", &id)
                            .label("Show the new request")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.terminal.shown.insert(id.clone(), key.clone());
                                view.terminal.error = None;
                                cx.notify();
                            })),
                    ),
            )
    }

    /// Why the last change to a device's Terminal was refused.
    pub(super) fn terminal_error(&self, p: Palette) -> Option<Div> {
        let error = self.terminal.error.clone()?;
        let error = hint(error, p).text_color(p.red);
        Some(error.debug_selector(|| "terminal-error".into()))
    }

    /// What was taken away and is not in the store yet, while the host notes it.
    pub(super) fn terminals_not_saved(&self, p: Palette, cx: &App) -> Vec<Div> {
        let shown = main_window_notes(cx).into_iter().enumerate();
        let rows = shown.map(|(at, text)| {
            hint(text, p)
                .text_color(p.red)
                .debug_selector(move || format!("terminal-not-saved-{at}"))
        });
        rows.collect()
    }

    pub(super) fn networks_card(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let access = terminal_access::access(cx)?;
        let networks = access.networks.clone();
        let more = (access.not_allowed_more > 0).then(|| {
            let more = terminal_words::more_found(access.not_allowed_more);
            hint(
                format!("And {more} not allowed on this Mac. Remove those listed to see them."),
                p,
            )
            .text_color(p.red)
            .debug_selector(|| "terminal-not-allowed-more".into())
        });
        let not_allowed: Vec<_> = (access.not_allowed.iter())
            .filter_map(|found| Some((found.id.clone(), plain_name(found.network.as_deref()?))))
            .collect();
        let not_allowed = not_allowed.iter().map(|(id, network)| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(mono_font())
                        .child(network.clone()),
                )
                .child(
                    hint("Not allowed on this Mac: it does nothing", p)
                        .flex_1()
                        .text_color(p.red),
                )
                .child(self.remove_not_allowed(id, cx))
        });
        let not_allowed: Vec<_> = not_allowed.collect();
        let rows = networks.iter().map(|network| {
            let shown = network.clone();
            let removed = network.clone();
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono_font())
                                .child(shown),
                        )
                        .child(
                            button(SharedString::from(format!("remove-network-{network}")))
                                .debug_selector({
                                    let name = format!("remove-network-{network}");
                                    move || name
                                })
                                .danger()
                                .xsmall()
                                .label("Remove")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.set_network(removed.clone(), false, cx)
                                })),
                        ),
                )
                .children(terminal_words::network_warning(network).map(|text| warning(text, p)))
        });
        let add = match &self.terminal.adding {
            // Without terminals one can only be removed.
            _ if !terminal_access::on(cx) => div(),
            None => div().flex().child(
                button("add-network")
                    .debug_selector(|| "add-network".into())
                    .label("Add a network…")
                    .on_click(cx.listener(|view, _, window, cx| view.start_adding(window, cx))),
            ),
            Some(input) => div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(220.)).child(Input::new(input).small()))
                .child(
                    button("save-network")
                        .primary()
                        .label("Add")
                        .on_click(cx.listener(|view, _, _, cx| view.add_typed_network(cx))),
                )
                .child(
                    button("cancel-network")
                        .ghost()
                        .label("Cancel")
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.terminal.adding = None;
                            view.terminal.network_error = None;
                            cx.notify();
                        })),
                ),
        };
        let error = self.terminal.network_error.clone();
        Some(
            card(p)
                .debug_selector(|| "terminal-networks".into())
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Where Terminal works"),
                )
                .when(networks.is_empty(), |card| {
                    card.child(warning(
                        "No network is listed, so no terminal opens from anywhere.",
                        p,
                    ))
                })
                .children(rows)
                .children(not_allowed)
                .children(more)
                .child(add)
                .children(error.map(|error| hint(error, p).text_color(p.red)))
                .child(hint(
                    "A device anywhere else is refused, even with Face ID. Any device on these networks passes this check, so keep them small. Removing one ends the terminals attached from it. A request from a network not listed offers to add it.",
                    p,
                )),
        )
    }

    fn start_adding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("192.168.2.0/24 or one address"));
        cx.subscribe(&input, |view: &mut Self, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.add_typed_network(cx);
            }
        })
        .detach();
        input.update(cx, |input, cx| input.focus(window, cx));
        self.terminal.adding = Some(input);
        cx.notify();
    }

    fn add_typed_network(&mut self, cx: &mut Context<Self>) {
        let Some(input) = &self.terminal.adding else {
            return;
        };
        let network = input.read(cx).value().trim().to_owned();
        self.set_network(network, true, cx);
    }

    pub(super) fn terminal_history_card(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let rows = terminal_words::history_rows(terminal_access::history(cx)?);
        let hidden = match self.terminal.whole_history {
            true => 0,
            false => rows.len().saturating_sub(ROWS),
        };
        let shown = rows.len() - hidden;
        let header = HistoryRow {
            at: 0,
            device: ShownName {
                name: "Device".into(),
                id: String::new(),
            },
            opened: "When".into(),
            closed: "Closed".into(),
            ended: "How it ended".into(),
            open_now: false,
        };
        let empty = rows.is_empty();
        let show_all = (hidden > 0).then(|| {
            div().flex().child(
                button("whole-terminal-history")
                    .ghost()
                    .xsmall()
                    .label(format!("Show all {}", rows.len()))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.terminal.whole_history = true;
                        cx.notify();
                    })),
            )
        });
        Some(
            card(p)
                .debug_selector(|| "terminal-history".into())
                .child(
                    title("history", "Terminal history".into(), p).child(hint("Last 30 days", p)),
                )
                .when(empty, |card| card.child(hint("No terminal has been opened.", p)))
                .when(!empty, |card| {
                    card.child(history_row(&header, p).text_color(p.subtle))
                })
                .children(rows[..shown].iter().map(|row| history_row(row, p)))
                .children(show_all)
                .child(hint(
                    "When each terminal opened and closed, and each change to who may use one. Wiffletree does not record what was typed or shown.",
                    p,
                )),
        )
    }
}

fn history_row(row: &HistoryRow, p: Palette) -> Div {
    let when = |text: &str| div().w(px(124.)).flex_none().child(text.to_owned());
    div()
        .flex()
        .gap_3()
        .text_size(px(font::SMALL))
        .child(row.device.label(p).flex_1())
        .child(when(&row.opened))
        .child(when(&row.closed))
        .child(
            div()
                .w(px(180.))
                .flex_none()
                .when(row.open_now, |cell| cell.text_color(p.yellow))
                .child(row.ended.clone()),
        )
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's own `test` attribute would shadow the standard one.
    use super::{Card, Column, EXPLANATION, Settings, card_of, keep_shown, main_window_notes};
    use crate::terminal_access::{
        access,
        tests::{Mac, Phone, click, draw, main_window, set_up, until},
    };
    use crate::terminal_words::tests::device;
    use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
    use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
    use std::collections::HashMap;
    use workspace_core::{pairing::KeyPair, *};

    fn request(key: &str) -> TerminalRequest {
        TerminalRequest {
            key_id: key.into(),
            address: "192.168.2.7".into(),
            asked_at: 10_000,
            allow_at: 16_000,
            another_key: false,
        }
    }
    fn setup(request: Option<TerminalRequest>) -> TerminalSetup {
        TerminalSetup {
            shown_at: 0,
            expires_at: 120_000,
            request,
        }
    }
    fn waiting(key: Option<&str>) -> Vec<TerminalAccessDevice> {
        let mut phone = device("a", "iPhone");
        phone.setup = Some(setup(key.map(request)));
        vec![phone]
    }

    #[test]
    fn a_code_shows_only_while_it_is_this_pages_own_and_in_time() {
        let none = setup(None);
        let card = |expires_at, now| card_of(&none, expires_at, None, now);
        assert_eq!(card(Some(120_000), 0), Some(Card::Code));
        assert_eq!(
            card(Some(119_998), 0),
            Some(Card::Code),
            "the host's jitter"
        );
        assert_eq!(
            card(Some(110_000), 0),
            Some(Card::CodeElsewhere),
            "an older one"
        );
        assert_eq!(card(None, 0), Some(Card::CodeElsewhere));
        assert_eq!(card(Some(120_000), 120_000), None);
    }

    #[test]
    fn a_request_that_took_anothers_place_is_not_the_one_the_card_shows() {
        let mut shown = HashMap::new();
        keep_shown(&mut shown, &waiting(Some("first")));
        keep_shown(&mut shown, &waiting(Some("second")));
        assert_eq!(shown["a"], "first");
        let replaced = setup(Some(request("second")));
        let second = request("second");
        let card = |shown: &HashMap<_, _>| card_of(&replaced, None, shown.get("a"), 0);
        assert_eq!(card(&shown), Some(Card::Replaced(&second)));
        keep_shown(&mut shown, &waiting(None));
        assert!(shown.is_empty(), "no longer waiting");
        keep_shown(&mut shown, &waiting(Some("second")));
        assert_eq!(card(&shown), Some(Card::Request(&second)));
        keep_shown(&mut shown, &[]);
        assert!(shown.is_empty());
    }

    #[test]
    fn the_explanation_says_that_off_forgets_the_key() {
        assert!(EXPLANATION.contains("forgets the device's key"));
    }

    /// Settings as the window shows it, tall enough to draw its whole page.
    fn settings<'a>(
        mac: &Mac,
        home: &std::path::Path,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Settings>, &'a mut VisualTestContext) {
        set_up(mac, home, cx);
        let mut shown = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Settings::new(window, cx));
            shown = Some(view.clone());
            gpui_component::Root::new(view, window, cx)
        });
        cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(6000.)));
        let view = shown.unwrap();
        let page = view.clone();
        until("the page", cx, move |cx| {
            let devices = mac.ask(ask::terminal_access()).devices;
            cx.update(|_, cx| {
                page.read(cx).remote.is_some()
                    && access(cx).is_some_and(|access| access.devices.len() == devices.len())
            })
        });
        (view, cx)
    }
    /// Lets the host's wait pass, and the page ask it again as it does each second.
    fn settle(mac: &Mac, view: &Entity<Settings>, cx: &mut VisualTestContext) {
        let allow_at = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let setup = access(cx)?.devices[0].setup.clone()?;
                Some(setup.request?.allow_at)
            })
        };
        let before = allow_at(cx).unwrap();
        mac.settle();
        cx.update(|_, cx| view.update(cx, |view, cx| view.tick_terminal(cx)));
        until("the page to ask again", cx, |cx| {
            allow_at(cx).is_some_and(|at| at < before)
        });
        await_card("terminal-question", cx);
    }
    fn refused(view: &Entity<Settings>, cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| view.read(cx).terminal.error.clone())
    }
    fn answer(view: &Entity<Settings>, device: &str, key: &str, cx: &mut VisualTestContext) {
        cx.update(|_, cx| view.update(cx, |view, cx| view.answer_request(device, true, key, cx)));
        until("the refusal", cx, |cx| refused(view, cx).is_some());
    }
    /// The card an app draws that has not heard yet what the host will refuse.
    #[gpui::test]
    fn the_host_s_refusals_of_allow_are_shown_in_its_words(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired("iPhone");
        let qr = mac.ask(ask::terminal_enroll_open(phone.device.id()));
        let secret = BASE64.decode(qr.payload.terminal_secret).unwrap();
        phone.offer_with(&mac, &secret);
        let (view, cx) = settings(&mac, home.path(), cx);
        let (device, key) = (phone.device.id(), phone.face.id());
        answer(&view, &device, &key, cx);
        let early = "Nothing was allowed. This request only just came. Check what the device says, then allow it.";
        assert_eq!(refused(&view, cx).as_deref(), Some(early));
        mac.settle();
        phone.face = KeyPair::generate().unwrap();
        phone.offer_with(&mac, &secret);
        answer(&view, &device, &key, cx);
        let spoiled = "Nothing was allowed. Another key was offered with this code. Decline, and show a new code.";
        assert_eq!(refused(&view, cx).as_deref(), Some(spoiled));
        assert_eq!(column(&mac, AccessLevel::Control), Column::NotSetUp);
    }

    /// The key it asks for is in force already, from before: this Allow did nothing.
    #[gpui::test]
    fn a_refused_allow_of_a_key_in_force_says_nothing_was_allowed(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let (phone, view, cx) = waiting_page(&mac, home.path(), cx);
        settle(&mac, &view, cx);
        click_allow(&phone, cx);
        until("it to be allowed", cx, |_| mac.keys_stored() == 1);
        let mut phone = phone;
        phone.offer(&mac);
        let (device, key) = (phone.device.id(), phone.face.id());
        answer(&view, &device, &key, cx);
        let early = "Nothing was allowed. This request only just came. Check what the device says, then allow it.";
        assert_eq!(refused(&view, cx).as_deref(), Some(early));
    }

    /// Has the host take Allow, or never get it, and the connection drop before it answers.
    fn lose_allow(
        mac: &Mac,
        phone: &Phone,
        reaches: bool,
        view: &Entity<Settings>,
        cx: &mut VisualTestContext,
    ) {
        settle(mac, view, cx);
        mac.lose(!reaches, true);
        let (device, key) = (phone.device.id(), phone.face.id());
        view.update(cx, |view, cx| view.answer_request(&device, true, &key, cx));
        if reaches {
            until("the host to allow it", cx, |_| mac.keys_stored() == 1);
        } else {
            cx.run_until_parked();
        }
        assert_eq!(refused(view, cx), None, "nothing has answered");
    }
    /// A page whose phone's request waits.
    fn waiting_page<'a>(
        mac: &Mac,
        home: &std::path::Path,
        cx: &'a mut TestAppContext,
    ) -> (Phone, Entity<Settings>, &'a mut VisualTestContext) {
        let mut phone = mac.paired("iPhone");
        phone.offer(mac);
        let (view, cx) = settings(mac, home, cx);
        await_card("terminal-request", cx);
        (phone, view, cx)
    }
    const LOST: &str = "The connection to the host closed before it answered.";

    #[gpui::test]
    fn an_allow_whose_reply_was_lost_says_what_the_access_shows(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let (phone, view, cx) = waiting_page(&mac, home.path(), cx);
        lose_allow(&mac, &phone, true, &view, cx);
        mac.cut();
        let said = format!("The device was allowed. {LOST}");
        let unknown = format!("It is not known whether the device was allowed. {LOST}");
        until("what the access shows", cx, |cx| {
            let now = refused(&view, cx);
            assert!(
                now.is_none() || now.as_ref() == Some(&unknown) || now.as_ref() == Some(&said),
                "{now:?}"
            );
            now.as_ref() == Some(&said)
        });
        until("the card to go", cx, |cx| !shows("terminal-request", cx));
        cx.update(|_, cx| assert_eq!(view.read(cx).terminal.answering, None));
    }

    #[gpui::test]
    fn an_allow_lost_on_its_way_is_not_said_to_have_been_refused(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let (phone, view, cx) = waiting_page(&mac, home.path(), cx);
        lose_allow(&mac, &phone, false, &view, cx);
        mac.cut();
        let said = format!("{LOST} Asked again, this Mac does not list this key as allowed.");
        until("what the access shows", cx, |cx| {
            refused(&view, cx).as_ref() == Some(&said)
        });
        await_card("terminal-request", cx);
        click_allow(&phone, cx);
        until("it to be allowed", cx, |_| mac.keys_stored() == 1);
    }

    #[gpui::test]
    fn an_allow_is_not_known_of_while_the_access_cannot_be_read(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let (phone, view, cx) = waiting_page(&mac, home.path(), cx);
        lose_allow(&mac, &phone, true, &view, cx);
        // It never connects again, so the read fails too.
        mac.bridge.shutdown();
        let said = format!("It is not known whether the device was allowed. {LOST}");
        until("that it is not known", cx, |cx| {
            refused(&view, cx).as_ref() == Some(&said)
                && view.read_with(cx, |view, _| view.terminal.answering.is_none())
        });
        let shown = view.read_with(cx, |view, _| view.terminal.shown.clone());
        assert_eq!(shown.get(&phone.device.id()), Some(&phone.face.id()));
    }

    /// Everything of Terminal on the page that a build without it does not show by itself.
    const PARTS: [&str; 4] = [
        "terminal-column",
        "terminal-explanation",
        "terminal-networks",
        "terminal-history",
    ];
    fn parts(cx: &mut VisualTestContext) -> [bool; 4] {
        PARTS.map(|part| shows(part, cx))
    }
    fn until_nothing_is_left(phone: Option<&Phone>, cx: &mut VisualTestContext) {
        until("Terminal to go", cx, |cx| parts(cx) == [false; 4]);
        if let Some(phone) = phone {
            assert!(!shows(named("terminal-cell", phone), cx));
            assert!(!shows(named("set-up-terminal", phone), cx));
        }
    }
    fn held(cx: &mut VisualTestContext) {
        until("the history", cx, |cx| {
            cx.update(|_, cx| crate::terminal_access::history(cx).is_some())
        });
    }

    #[gpui::test]
    fn without_terminals_the_page_shows_none_of_it(cx: &mut TestAppContext) {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        mac.ask(ask::terminal_set_network("127.0.0.1/32".into(), false));
        let phone = mac.paired("iPhone");
        mac.turn_off();
        let (view, cx) = settings(&mac, home.path(), cx);
        held(cx);
        until_nothing_is_left(Some(&phone), cx);
        // What the host refuses is shown all the same.
        let device = phone.device.id();
        view.update(cx, |view, cx| view.open_code(device, cx));
        until("the refusal", cx, |cx| refused(&view, cx).is_some());
        assert_eq!(refused(&view, cx).as_deref(), Some(TERMINALS_OFF));
    }

    #[gpui::test]
    fn with_terminals_the_page_shows_all_of_it(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        mac.ask(ask::terminal_set_network("127.0.0.1/32".into(), false));
        let phone = mac.paired("iPhone");
        let (_, cx) = settings(&mac, home.path(), cx);
        held(cx);
        assert_eq!(parts(cx), [true; 4]);
        assert!(shows(named("set-up-terminal", &phone), cx));
        assert!(shows("add-network", cx));
    }

    #[gpui::test]
    fn without_terminals_a_key_is_shown_with_the_switch_that_turns_it_off(cx: &mut TestAppContext) {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        mac.ask(ask::terminal_set_network("127.0.0.1/32".into(), false));
        let phone = mac.phone("iPhone");
        mac.turn_off();
        let (view, cx) = settings(&mac, home.path(), cx);
        held(cx);
        assert_eq!(parts(cx), [true; 4]);
        assert!(!shows(named("set-up-terminal", &phone), cx));
        assert!(!shows("add-network", cx));
        click_switch(&phone, cx);
        until_nothing_is_left(Some(&phone), cx);
        assert_eq!(mac.keys_stored(), 0);
        assert_eq!(refused(&view, cx), None);
    }

    /// No device is paired and remote access is off, so nothing else would show.
    #[gpui::test]
    fn without_terminals_a_network_is_shown_with_remove(cx: &mut TestAppContext) {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        mac.ask(ask::set_remote_access(false));
        mac.turn_off();
        let (_, cx) = settings(&mac, home.path(), cx);
        await_card("remove-network-127.0.0.1/32", cx);
        assert!(!shows("add-network", cx));
        click("remove-network-127.0.0.1/32", cx);
        until_nothing_is_left(None, cx);
        assert_eq!(
            mac.ask(ask::terminal_access()).networks,
            Vec::<String>::new()
        );
    }

    #[gpui::test]
    fn without_terminals_what_this_mac_did_not_allow_is_shown_with_remove(cx: &mut TestAppContext) {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        mac.ask(ask::terminal_set_network("127.0.0.1/32".into(), false));
        let phone = mac.paired("iPhone");
        mac.turn_off();
        let key = "INSERT INTO terminal_keys (device_id, public_key) VALUES (?1, x'04')";
        plant(&mac, key, &phone.device.id());
        let network = "INSERT INTO terminal_networks (network) VALUES (?1)";
        plant(&mac, network, "10.0.0.0/24");
        let (_, cx) = settings(&mac, home.path(), cx);
        for found in mac.ask(ask::terminal_access()).not_allowed {
            let remove: &'static str = format!("remove-not-allowed-{}", found.id).leak();
            await_card(remove, cx);
            click(remove, cx);
            until("it to go", cx, |cx| !shows(remove, cx));
        }
        until_nothing_is_left(Some(&phone), cx);
        assert_eq!(mac.keys_stored(), 0);
    }

    /// A host of another build may still hold one.
    #[gpui::test]
    fn without_terminals_a_request_can_only_be_declined_and_a_code_cancelled(
        cx: &mut TestAppContext,
    ) {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        mac.ask(ask::terminal_set_network("127.0.0.1/32".into(), false));
        mac.app_on = false;
        let (mut asked, code) = (mac.paired("iPhone"), mac.paired("iPad"));
        asked.offer(&mac);
        mac.ask(ask::terminal_enroll_open(code.device.id()));
        mac.settle();
        let (_, cx) = settings(&mac, home.path(), cx);
        await_card(named("decline-terminal", &asked), cx);
        assert!(!shows(named("allow-terminal", &asked), cx));
        assert!(!shows("terminal-question", cx));
        assert!(!shows(named("offer-127.0.0.1/32", &asked), cx));
        assert!(!shows(named("new-terminal-code", &code), cx));
        click(named("decline-terminal", &asked), cx);
        until("the request to go", cx, |_| !set_up_at(&mac, &asked));
        await_card(named("cancel-terminal", &code), cx);
        assert_eq!(parts(cx), [true; 4]);
        click(named("cancel-terminal", &code), cx);
        until("the code to go", cx, |_| !set_up_at(&mac, &code));
        until_nothing_is_left(Some(&code), cx);
    }

    /// Writes into the store as another program would.
    fn plant(mac: &Mac, sql: &str, value: &str) {
        let store = rusqlite::Connection::open(mac.path().join("workspace.sqlite3")).unwrap();
        store.pragma_update(None, "foreign_keys", false).unwrap();
        store.execute(sql, [value]).unwrap();
    }

    #[gpui::test]
    fn a_planted_key_and_network_are_shown_without_a_switch_and_removed(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.paired("iPhone");
        let key = "INSERT INTO terminal_keys (device_id, public_key) VALUES (?1, x'04')";
        plant(&mac, key, &phone.device.id());
        let network = "INSERT INTO terminal_networks (network) VALUES (?1)";
        plant(&mac, network, "10.0.0.0/24\n\u{202e}");
        let (view, cx) = settings(&mac, home.path(), cx);
        let found = mac.ask(ask::terminal_access()).not_allowed;
        assert_eq!(found.len(), 2);
        let remove = |found: &TerminalNotAllowed| -> &'static str {
            format!("remove-not-allowed-{}", found.id).leak()
        };
        for found in &found {
            await_card(remove(found), cx);
        }
        assert!(!shows(named("set-up-terminal", &phone), cx));
        click_switch(&phone, cx);
        assert_eq!(column(&mac, AccessLevel::Control), Column::NotSetUp);
        for (at, gone) in found.iter().enumerate() {
            click(remove(gone), cx);
            until("it to be removed", cx, |_| {
                mac.ask(ask::terminal_access()).not_allowed.len() == 1 - at
            });
            until("its row to go", cx, |cx| !shows(remove(gone), cx));
        }
        assert_eq!(refused(&view, cx), None);
        assert!(shows(named("set-up-terminal", &phone), cx));
    }

    /// The host says nothing of what another program writes until it is asked.
    #[gpui::test]
    fn a_network_planted_while_the_page_is_open_appears(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        mac.paired("iPhone");
        let (_, cx) = settings(&mac, home.path(), cx);
        let network = "INSERT INTO terminal_networks (network) VALUES (?1)";
        plant(&mac, network, "10.0.0.0/24");
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(6));
        until("the page to ask again", cx, |cx| {
            cx.update(|_, cx| access(cx).is_some_and(|access| access.not_allowed.len() == 1))
        });
    }

    #[gpui::test]
    fn a_planted_key_of_a_device_that_is_not_paired_is_shown_too(cx: &mut TestAppContext) {
        // No device is paired and remote access is off, so nothing else would show.
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        mac.ask(ask::set_remote_access(false));
        let key = "INSERT INTO terminal_keys (device_id, public_key) VALUES (?1, x'04')";
        plant(&mac, key, &"b07d22e4".repeat(8));
        let (_, cx) = settings(&mac, home.path(), cx);
        let found = mac.ask(ask::terminal_access()).not_allowed.remove(0);
        let remove: &'static str = format!("remove-not-allowed-{}", found.id).leak();
        await_card(remove, cx);
        click(remove, cx);
        until("it to go", cx, |cx| !shows(remove, cx));
    }

    #[gpui::test]
    fn the_card_asks_nothing_and_allows_nothing_until_the_host_says_so(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired("iPhone");
        phone.offer(&mac);
        let (view, cx) = settings(&mac, home.path(), cx);
        await_card("terminal-request", cx);
        assert!(!shows("terminal-question", cx));
        click(named("allow-terminal", &phone), cx);
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(view.read(cx).terminal.answering, None));
        assert_eq!(refused(&view, cx), None, "nothing was sent");
        settle(&mac, &view, cx);
        click_allow(&phone, cx);
        until("the switch", cx, |_| {
            column(&mac, AccessLevel::Control) != Column::NotSetUp
        });
    }

    #[gpui::test]
    fn once_another_key_was_offered_there_is_no_allow(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired("iPhone");
        let qr = mac.ask(ask::terminal_enroll_open(phone.device.id()));
        let secret = BASE64.decode(qr.payload.terminal_secret).unwrap();
        phone.offer_with(&mac, &secret);
        let (_, cx) = settings(&mac, home.path(), cx);
        await_card(named("allow-terminal", &phone), cx);
        phone.face = KeyPair::generate().unwrap();
        phone.offer_with(&mac, &secret);
        until("Allow to go", cx, |cx| {
            !shows(named("allow-terminal", &phone), cx)
        });
        assert!(shows(named("decline-terminal", &phone), cx));
        assert!(!shows("terminal-question", cx));
    }

    fn shows(selector: &'static str, cx: &mut VisualTestContext) -> bool {
        draw(cx);
        cx.debug_bounds(selector).is_some()
    }
    fn await_card(selector: &'static str, cx: &mut VisualTestContext) {
        until(selector, cx, |cx| shows(selector, cx));
    }
    fn column(mac: &Mac, level: AccessLevel) -> Column {
        let access = mac.ask(ask::terminal_access());
        Column::of(Some(&access), &access.devices[0].device_id, level)
    }
    fn named(start: &str, phone: &Phone) -> &'static str {
        format!("{start}-{}", phone.device.id()).leak()
    }
    /// Lets Allow stand for as long as it waits before it takes a press.
    fn let_stand(cx: &mut VisualTestContext) {
        draw(cx);
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();
        draw(cx);
    }
    fn click_allow(phone: &Phone, cx: &mut VisualTestContext) {
        let_stand(cx);
        click(named("allow-terminal", phone), cx);
    }
    /// Clicks the switch, which is at the top left of its cell.
    fn click_switch(phone: &Phone, cx: &mut VisualTestContext) {
        draw(cx);
        let cell = cx.debug_bounds(named("terminal-cell", phone)).unwrap();
        let switch = cell.origin + gpui::point(gpui::px(12.), gpui::px(9.));
        cx.simulate_click(switch, gpui::Modifiers::default());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn set_up_shows_a_code_and_allow_turns_on_the_key_that_was_scanned(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired("iPhone");
        let (view, cx) = settings(&mac, home.path(), cx);
        click_switch(&phone, cx);
        assert_eq!(column(&mac, AccessLevel::Control), Column::NotSetUp);
        click(named("set-up-terminal", &phone), cx);
        await_card("terminal-code", cx);
        assert!(
            !shows(named("allow-terminal", &phone), cx),
            "nothing was scanned"
        );
        // A code of its own, as the page's is never shown to a test.
        phone.offer(&mac);
        await_card("terminal-request", cx);
        assert!(!shows("terminal-code", cx));
        settle(&mac, &view, cx);
        click_allow(&phone, cx);
        let on = Column::On {
            key: crate::terminal_words::short_key(&phone.face.id()),
        };
        until("the switch", cx, |_| {
            column(&mac, AccessLevel::Control) == on
        });
        until("the card to go", cx, |cx| !shows("terminal-request", cx));
        cx.update(|_, cx| assert_eq!(view.read(cx).terminal.error, None));
    }

    #[gpui::test]
    fn a_code_this_page_can_no_longer_show_stops_working(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.paired("iPhone");
        let (_, cx) = settings(&mac, home.path(), cx);
        click_switch(&phone, cx);
        click(named("set-up-terminal", &phone), cx);
        await_card("terminal-code", cx);
        assert!(mac.ask(ask::terminal_access()).devices[0].setup.is_some());
        mac.cut();
        until("the code to be closed", cx, |_| {
            let access = mac.try_ask(ask::terminal_access());
            access.is_ok_and(|access| access.devices[0].setup.is_none())
        });
        assert!(!shows("terminal-code", cx));
    }

    #[gpui::test]
    fn decline_forgets_the_request(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired("iPhone");
        phone.offer(&mac);
        let (_, cx) = settings(&mac, home.path(), cx);
        await_card("terminal-request", cx);
        click(named("decline-terminal", &phone), cx);
        until("the card to go", cx, |cx| !shows("terminal-request", cx));
        assert_eq!(column(&mac, AccessLevel::Control), Column::NotSetUp);
        assert!(mac.ask(ask::terminal_access()).devices[0].setup.is_none());
    }

    #[gpui::test]
    fn a_request_replaced_while_its_card_is_open_is_not_allowed_by_mistake(
        cx: &mut TestAppContext,
    ) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired("iPhone");
        phone.offer(&mac);
        let (view, cx) = settings(&mac, home.path(), cx);
        await_card("terminal-request", cx);
        let allow = cx.debug_bounds(named("allow-terminal", &phone)).unwrap();

        // Replaced, and what the click does is done before the app has heard of it.
        let (device, seen) = (phone.device.id(), phone.face.id());
        phone.face = KeyPair::generate().unwrap();
        phone.offer(&mac);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| view.answer_request(&device, true, &seen, cx))
        });
        let refused =
            |cx: &mut VisualTestContext| cx.update(|_, cx| view.read(cx).terminal.error.clone());
        let said = Some("Nothing was allowed. That request is no longer waiting.".to_owned());
        until("the refusal", cx, |cx| refused(cx).is_some());
        assert_eq!(refused(cx), said);
        assert_eq!(column(&mac, AccessLevel::Control), Column::NotSetUp);

        // Now the app knows, and the new request is not shown until asked for.
        await_card("terminal-replaced", cx);
        assert!(!shows(named("allow-terminal", &phone), cx));
        let show = cx.debug_bounds(named("show-replaced", &phone)).unwrap();
        assert!(show.right() < allow.left(), "a click where Allow was");
        click(named("show-replaced", &phone), cx);
        settle(&mac, &view, cx);
        click_allow(&phone, cx);
        until("the new key", cx, |_| {
            let devices = mac.ask(ask::terminal_access()).devices;
            devices[0].key_id == Some(phone.face.id())
        });
    }

    #[gpui::test]
    fn off_forgets_the_key_and_ends_the_terminals_and_view_only_has_no_switch_to_turn(
        cx: &mut TestAppContext,
    ) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.phone("iPhone");
        phone.open(&mac);
        let (_, cx) = settings(&mac, home.path(), cx);
        until("its terminal", cx, |cx| {
            cx.update(|_, cx| crate::terminal_access::open(cx).len() == 1)
        });
        click_switch(&phone, cx);
        until("it to end", cx, |cx| {
            cx.update(|_, cx| crate::terminal_access::open(cx).is_empty())
        });
        assert_eq!(column(&mac, AccessLevel::Control), Column::NotSetUp);
        let history = mac.ask(ask::terminal_history());
        assert_eq!(history.sessions[0].reason, Some(TerminalEndReason::Revoked));

        mac.ask(ask::set_device_level(
            phone.device.id(),
            AccessLevel::ViewOnly,
        ));
        cx.update(|_, cx| crate::terminal_access::refresh(cx));
        until("the level", cx, |cx| {
            cx.update(|_, cx| {
                Column::of(access(cx), &phone.device.id(), AccessLevel::Control)
                    == Column::NeedsControl
            })
        });
        assert!(!shows(named("set-up-terminal", &phone), cx));
        click_switch(&phone, cx);
        assert_eq!(column(&mac, AccessLevel::ViewOnly), Column::NeedsControl);
    }

    #[gpui::test]
    fn a_code_nobody_can_see_stops_working(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.paired("iPhone");
        let (view, cx) = settings(&mac, home.path(), cx);
        click(named("set-up-terminal", &phone), cx);
        await_card("terminal-code", cx);
        cx.update(|_, cx| view.update(cx, |view, cx| view.close_unseen_code(cx)));
        until("it to be forgotten", cx, |_| {
            mac.ask(ask::terminal_access()).devices[0].setup.is_none()
        });
        until("the code to go", cx, |cx| !shows("terminal-code", cx));
    }

    /// Whether the phone has a code or a request at the host.
    fn set_up_at(mac: &Mac, phone: &Phone) -> bool {
        let devices = mac.ask(ask::terminal_access()).devices.into_iter();
        (devices.filter(|d| d.device_id == phone.device.id())).any(|d| d.setup.is_some())
    }
    /// Opens Settings over the main window, with a code shown for `phone`.
    fn show_code(phone: &Phone, cx: &mut VisualTestContext) {
        cx.update(|_, cx| Settings::open_at_remote_access(cx));
        until("Settings", cx, |cx| {
            cx.update(|_, cx| Settings::shown(cx).is_some_and(|v| v.read(cx).remote.is_some()))
        });
        let view = cx.update(|_, cx| Settings::shown(cx)).unwrap();
        let device = phone.device.id();
        view.update(cx, |view, cx| view.open_code(device, cx));
        until("the code", cx, |cx| {
            view.read_with(cx, |view, _| view.terminal.qr.is_some())
        });
    }

    /// What the host says of a change it could not save.
    const UNSAVED: &str = "The change could not be saved, so access is refused only until Wiffletree restarts. It keeps trying to save it";

    fn says_unsaved(said: Option<String>) -> bool {
        said.is_some_and(|said| said.starts_with(UNSAVED))
    }

    #[gpui::test]
    fn what_was_not_saved_is_said_in_the_host_s_words_and_in_red_until_it_is(
        cx: &mut TestAppContext,
    ) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.phone("iPhone");
        let (_, cx) = main_window(&mac, home.path(), cx);
        cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(6000.)));
        cx.update(|_, cx| Settings::open_at_remote_access(cx));
        until("Settings", cx, |cx| {
            cx.update(|_, cx| Settings::shown(cx).is_some_and(|v| v.read(cx).remote.is_some()))
        });
        let view = cx.update(|_, cx| Settings::shown(cx)).unwrap();
        for table in ["terminal_keys", "terminal_networks"] {
            mac.sql(&format!(
                "CREATE TRIGGER keep_{table} BEFORE DELETE ON {table} BEGIN SELECT RAISE(ABORT, 'full'); END"
            ));
        }
        assert!(!shows("terminal-not-saved-0", cx));
        click_switch(&phone, cx);
        until("the host's words", cx, |cx| {
            says_unsaved(view.read_with(cx, |view, _| view.terminal.error.clone()))
        });
        // It is denied all the same, and shown so.
        until("the switch", cx, |cx| {
            cx.update(|_, cx| {
                let level = AccessLevel::Control;
                !matches!(
                    Column::of(access(cx), &phone.device.id(), level),
                    Column::On { .. }
                )
            })
        });
        await_card("terminal-not-saved-0", cx);
        view.update(cx, |view, cx| {
            view.set_network("127.0.0.1/32".into(), false, cx)
        });
        until("the host's words of the network", cx, |cx| {
            says_unsaved(view.read_with(cx, |view, _| view.terminal.network_error.clone()))
        });
        await_card("terminal-not-saved-1", cx);

        for table in ["terminal_keys", "terminal_networks"] {
            mac.sql(&format!("DROP TRIGGER keep_{table}"));
        }
        until("both to be saved", cx, |cx| {
            mac.settle();
            cx.update(|_, cx| crate::terminal_access::refresh(cx));
            !shows("terminal-not-saved-0", cx) && !shows("terminal-not-saved-1", cx)
        });
    }

    /// The unsaved changes are in the host's memory and their notes in its store, so after a
    /// restart the note is there, nothing retries, and what it is about is allowed again.
    #[gpui::test]
    fn a_not_saved_note_from_before_a_restart_is_true_and_taking_it_away_again_works(
        cx: &mut TestAppContext,
    ) {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.phone("iPhone");
        let (_, cx) = main_window(&mac, home.path(), cx);
        cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(6000.)));
        cx.update(|_, cx| Settings::open_at_remote_access(cx));
        until("Settings", cx, |cx| {
            cx.update(|_, cx| Settings::shown(cx).is_some_and(|v| v.read(cx).remote.is_some()))
        });
        let tables = ["terminal_keys", "terminal_networks"];
        for table in tables {
            mac.sql(&format!(
                "CREATE TRIGGER keep_{table} BEFORE DELETE ON {table} BEGIN SELECT RAISE(ABORT, 'full'); END"
            ));
        }
        click_switch(&phone, cx);
        await_card("terminal-not-saved-0", cx);
        click("remove-network-127.0.0.1/32", cx);
        await_card("terminal-not-saved-1", cx);

        mac.stop();
        for table in tables {
            mac.sql(&format!("DROP TRIGGER keep_{table}"));
        }
        mac.serve();
        let allowed = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                let on = Column::of(access(cx), &phone.device.id(), AccessLevel::Control);
                let networks = access(cx).is_some_and(|a| !a.networks.is_empty());
                (matches!(on, Column::On { .. }), networks)
            })
        };
        until("both to be allowed again", cx, |cx| {
            allowed(cx) == (true, true)
        });
        // Longer than the host takes between tries: nothing retries.
        for _ in 0..3 {
            mac.settle();
            mac.ask(ask::terminal_access());
        }
        let device = format!(
            "Taking Terminal away from iPhone ({}) was not saved. If it is still allowed, take it away again.",
            &phone.device.id()[..8]
        );
        let network = "Removing the network 127.0.0.1/32 was not saved. If it is still listed, remove it again.";
        let said = |cx: &mut VisualTestContext| cx.update(|_, cx| main_window_notes(cx));
        until("the notes", cx, |cx| said(cx).len() == 2);
        assert_eq!(said(cx), [device, network.to_owned()]);
        assert_eq!(allowed(cx), (true, true));
        assert!(shows("terminal-not-saved-0", cx) && shows("terminal-not-saved-1", cx));

        click_switch(&phone, cx);
        until("the device's line to go", cx, |cx| said(cx) == [network]);
        assert_eq!(allowed(cx), (false, true));
        click("remove-network-127.0.0.1/32", cx);
        until("the network's line to go", cx, |cx| said(cx).is_empty());
        assert_eq!(allowed(cx), (false, false));
        until("the red to go", cx, |cx| !shows("terminal-not-saved-0", cx));
    }

    #[gpui::test]
    fn a_level_that_was_not_saved_is_said_in_the_host_s_words(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.phone("iPhone");
        let (view, cx) = settings(&mac, home.path(), cx);
        mac.sql(
            "CREATE TRIGGER keep BEFORE UPDATE ON devices BEGIN SELECT RAISE(ABORT, 'full'); END",
        );
        let lower = ask::set_device_level(phone.device.id(), AccessLevel::ViewOnly);
        view.update(cx, |view, cx| view.ask_remote(lower, cx));
        until("the host's words", cx, |cx| {
            says_unsaved(view.read_with(cx, |view, _| view.remote_error.clone()))
        });
    }

    #[gpui::test]
    fn how_many_more_were_planted_than_are_listed_is_said(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let (_, cx) = settings(&mac, home.path(), cx);
        assert!(!shows("terminal-not-allowed-more", cx));
        for at in 0..52 {
            mac.sql(&format!(
                "INSERT INTO terminal_networks (network) VALUES ('10.0.{at}.0/24')"
            ));
        }
        cx.update(|_, cx| crate::terminal_access::refresh(cx));
        await_card("terminal-not-allowed-more", cx);
        cx.update(|_, cx| assert_eq!(access(cx).unwrap().not_allowed_more, 2));
    }

    #[gpui::test]
    fn the_host_s_refusal_with_remote_access_off_is_shown(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired("iPhone");
        phone.offer(&mac);
        let (view, cx) = settings(&mac, home.path(), cx);
        await_card("terminal-request", cx);
        mac.ask(ask::set_remote_access(false));
        // Before the page has heard of it.
        let (device, key) = (phone.device.id(), phone.face.id());
        view.update(cx, |view, cx| view.open_code(device.clone(), cx));
        until("the refusal to set up", cx, |cx| {
            refused(&view, cx).is_some()
        });
        assert_eq!(
            refused(&view, cx).as_deref(),
            Some("Turn on remote access first")
        );
        answer(&view, &device, &key, cx);
        let said = "Nothing was allowed. Turn on remote access first.";
        until("the refusal to allow", cx, |cx| {
            refused(&view, cx).as_deref() == Some(said)
        });
    }

    #[gpui::test]
    fn closing_settings_and_turning_to_another_host_close_the_code(cx: &mut TestAppContext) {
        use gpui_component::WindowExt as _;
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.paired("iPhone");
        let (_, cx) = main_window(&mac, home.path(), cx);
        for closes in ["Settings closing", "another host"] {
            show_code(&phone, cx);
            assert!(set_up_at(&mac, &phone));
            cx.update(|window, cx| match closes {
                "another host" => {
                    crate::select_host(crate::HostChoice::Remote("away".into()), window, cx)
                }
                _ => window.close_all_dialogs(cx),
            });
            until(closes, cx, |_| !set_up_at(&mac, &phone));
        }
    }

    #[gpui::test]
    fn with_remote_access_off_no_code_or_request_stays(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let (mut asked, shown) = (mac.paired("iPhone"), mac.paired("iPad"));
        asked.offer(&mac);
        let (view, cx) = settings(&mac, home.path(), cx);
        await_card("terminal-request", cx);
        click(named("set-up-terminal", &shown), cx);
        await_card("terminal-code", cx);
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.ask_remote(ask::set_remote_access(false), cx)
            })
        });
        until("the cards to go", cx, |cx| {
            !shows("terminal-request", cx) && !shows("terminal-code", cx)
        });
        until("the host to forget both", cx, |_| {
            !set_up_at(&mac, &asked) && !set_up_at(&mac, &shown)
        });
        // Nothing can be set up while it is off.
        click(named("set-up-terminal", &shown), cx);
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, _| view.terminal.opening.is_none()));
        assert!(!set_up_at(&mac, &shown));
    }

    /// The host opens the code after it went off: nothing but the page's close ends it.
    #[gpui::test]
    fn a_code_on_its_way_when_remote_access_goes_off_is_closed(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.paired("iPhone");
        let (view, cx) = settings(&mac, home.path(), cx);
        let device = phone.device.id();
        view.update(cx, |view, cx| {
            view.ask_remote(ask::set_remote_access(false), cx);
            view.open_code(device, cx);
        });
        until("the page to hear of it", cx, |cx| {
            view.read_with(cx, |view, _| view.remote_is_off())
        });
        until("the code to be closed", cx, |cx| {
            view.read_with(cx, |view, _| view.terminal.opening.is_none())
                && !set_up_at(&mac, &phone)
        });
        assert!(view.read_with(cx, |view, _| view.terminal.qr.is_none()));
    }

    #[gpui::test]
    fn no_card_is_drawn_while_remote_access_is_off_even_if_the_host_has_one(
        cx: &mut TestAppContext,
    ) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired("iPhone");
        phone.offer(&mac);
        let (view, cx) = settings(&mac, home.path(), cx);
        await_card("terminal-request", cx);
        view.update(cx, |view, cx| {
            view.remote.as_mut().unwrap().enabled = false;
            cx.notify();
        });
        assert!(!shows("terminal-request", cx));
    }

    #[gpui::test]
    fn each_of_two_requests_is_answered_by_its_own_card(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let (mut one, mut two) = (mac.paired("iPhone"), mac.paired("iPad"));
        let (view, cx) = settings(&mac, home.path(), cx);
        let mut both_wait = |cx: &mut VisualTestContext| {
            one.offer(&mac);
            two.offer(&mac);
            until("both cards", cx, |cx| {
                shows(named("decline-terminal", &one), cx)
                    && shows(named("decline-terminal", &two), cx)
            });
            let y = |phone: &Phone, cx: &mut VisualTestContext| {
                let name = named("decline-terminal", phone);
                cx.debug_bounds(name).unwrap().origin.y
            };
            let mut phones = [
                (y(&one, cx), one.device.id()),
                (y(&two, cx), two.device.id()),
            ];
            phones.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            phones.map(|(_, id)| id)
        };
        let waiting = |id: &str| {
            let devices = mac.ask(ask::terminal_access()).devices.into_iter();
            (devices.filter(|d| d.device_id == id)).any(|d| d.setup.is_some())
        };
        let of = |button: &str, id: &str| -> &'static str { format!("{button}-{id}").leak() };

        let [first, second] = both_wait(cx);
        click(of("decline-terminal", &second), cx);
        until("the second to be declined", cx, |_| !waiting(&second));
        assert!(waiting(&first), "and only it");
        until("its card to go", cx, |cx| {
            !shows(of("decline-terminal", &second), cx)
        });
        click(of("decline-terminal", &first), cx);
        until("the first to be declined", cx, |_| !waiting(&first));
        until("its card to go", cx, |cx| {
            !shows(of("decline-terminal", &first), cx)
        });

        let [first, second] = both_wait(cx);
        mac.settle();
        view.update(cx, |view, cx| view.tick_terminal(cx));
        await_card("terminal-question", cx);
        let_stand(cx);
        // Drawn again between the press and the release, as the countdown does each second.
        let allow = cx
            .debug_bounds(of("allow-terminal", &second))
            .unwrap()
            .center();
        let (left, none) = (gpui::MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_down(allow, left, none);
        view.update(cx, |_, cx| cx.notify());
        draw(cx);
        cx.simulate_mouse_up(allow, left, none);
        until("the second to be allowed", cx, |_| {
            let devices = mac.ask(ask::terminal_access()).devices.into_iter();
            (devices.filter(|d| d.enabled)).any(|d| d.device_id == second)
        });
        assert!(waiting(&first));
        let devices = mac.ask(ask::terminal_access()).devices;
        assert_eq!(devices.iter().filter(|d| d.enabled).count(), 1);
    }

    /// The lower card's Allow comes to where the upper one's was, and takes no press until it has
    /// stood there.
    #[gpui::test]
    fn presses_meant_for_one_allow_allow_nothing_else(cx: &mut TestAppContext) {
        use gpui::{MouseButton, MouseDownEvent, MouseUpEvent};
        let press = |at, click_count, cx: &mut VisualTestContext| {
            let (button, modifiers) = (MouseButton::Left, gpui::Modifiers::default());
            cx.simulate_event(MouseDownEvent {
                button,
                position: at,
                modifiers,
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(MouseUpEvent {
                button,
                position: at,
                modifiers,
                click_count,
            });
            cx.run_until_parked();
            draw(cx);
        };
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phones = [mac.paired("iPhone"), mac.paired("iPad")];
        let (view, cx) = settings(&mac, home.path(), cx);
        for phone in &mut phones {
            phone.offer(&mac);
        }
        for phone in &phones {
            await_card(named("allow-terminal", phone), cx);
        }
        mac.settle();
        view.update(cx, |view, cx| view.tick_terminal(cx));
        until("both questions", cx, |cx| {
            draw(cx);
            cx.debug_bounds("terminal-question").is_some()
        });
        let_stand(cx);
        let place = |phone, cx: &mut VisualTestContext| {
            draw(cx);
            cx.debug_bounds(named("allow-terminal", phone))
                .map(|bounds| bounds.center())
        };
        let [upper, lower] = {
            let [a, b] = &phones;
            match place(a, cx).unwrap().y < place(b, cx).unwrap().y {
                true => [a, b],
                false => [b, a],
            }
        };
        let at = place(upper, cx).unwrap();
        press(at, 1, cx);
        let allowed = || {
            let devices = mac.ask(ask::terminal_access()).devices;
            devices.iter().filter(|d| d.enabled).count()
        };
        until("the upper to be allowed", cx, |_| allowed() == 1);
        until("the lower to come up", cx, |cx| {
            place(lower, cx) == Some(at)
        });
        press(at, 2, cx);
        press(at, 1, cx);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(1900));
        press(at, 1, cx);
        assert_eq!(allowed(), 1, "only the upper");
        let_stand(cx);
        press(at, 1, cx);
        until("the lower to be allowed once it has stood", cx, |_| {
            allowed() == 2
        });
    }

    #[gpui::test]
    fn each_of_two_replaced_requests_and_network_offers_has_its_own_buttons(
        cx: &mut TestAppContext,
    ) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        mac.ask(ask::terminal_set_network("127.0.0.1/32".into(), false));
        let mut phones = [mac.paired("iPhone"), mac.paired("iPad")];
        for phone in &mut phones {
            phone.offer(&mac);
        }
        let (view, cx) = settings(&mac, home.path(), cx);
        for phone in &phones {
            await_card(named("decline-terminal", phone), cx);
        }
        for phone in &mut phones {
            phone.face = KeyPair::generate().unwrap();
            phone.offer(&mac);
        }
        for phone in &phones {
            await_card(named("show-replaced", phone), cx);
        }
        let y = |phone: &Phone, cx: &mut VisualTestContext| {
            let name = named("show-replaced", phone);
            cx.debug_bounds(name).unwrap().origin.y
        };
        if y(&phones[0], cx) > y(&phones[1], cx) {
            phones.reverse();
        }
        let [upper, lower] = &phones;
        click(named("show-replaced", lower), cx);
        await_card(named("decline-terminal", lower), cx);
        assert!(shows(named("show-replaced", upper), cx));
        phones[1].face = KeyPair::generate().unwrap();
        phones[1].offer(&mac);
        await_card(named("decline-replaced", &phones[1]), cx);
        let [upper, lower] = &phones;
        click(named("decline-replaced", lower), cx);
        until("the lower to be declined", cx, |_| !set_up_at(&mac, lower));
        assert!(set_up_at(&mac, upper), "and only it");
        click(named("decline-replaced", upper), cx);
        until("the upper to be declined", cx, |_| !set_up_at(&mac, upper));
        until("no card", cx, |cx| !shows("terminal-replaced", cx));

        for phone in &mut phones {
            phone.offer(&mac);
        }
        let [upper, lower] = &phones;
        await_card(named("decline-terminal", upper), cx);
        await_card(named("decline-terminal", lower), cx);
        mac.settle();
        view.update(cx, |view, cx| view.tick_terminal(cx));
        let offer = |phone| named("offer-127.0.0.1/32", phone);
        await_card(offer(upper), cx);
        await_card(offer(lower), cx);
        click(offer(lower), cx);
        until("the network", cx, |_| {
            mac.ask(ask::terminal_access()).networks == ["127.0.0.1/32"]
        });
    }

    #[gpui::test]
    fn a_click_on_the_switch_of_a_device_not_set_up_does_nothing(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired("iPhone");
        phone.offer(&mac);
        let (_, cx) = settings(&mac, home.path(), cx);
        await_card("terminal-request", cx);
        click_switch(&phone, cx);
        // Whatever the click sent is answered before this.
        mac.ask(ask::terminal_access());
        assert!(
            set_up_at(&mac, &phone),
            "turning it off would forget the request"
        );
    }

    #[gpui::test]
    fn a_network_is_refused_in_words_and_removed(cx: &mut TestAppContext) {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        mac.paired("iPhone");
        let (view, cx) = settings(&mac, home.path(), cx);
        let set = |network: &str, allowed, cx: &mut VisualTestContext| {
            let network = network.to_owned();
            cx.update(|_, cx| view.update(cx, |view, cx| view.set_network(network, allowed, cx)));
        };
        let error = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| view.read(cx).terminal.network_error.clone())
        };
        for (network, words) in [
            ("0.0.0.0/0", "0.0.0.0/0 holds public addresses"),
            (
                "192.168.2.7/24",
                "A network starts at its first address: 192.168.2.0/24",
            ),
        ] {
            set(network, true, cx);
            until(network, cx, |cx| error(cx).as_deref() == Some(words));
        }
        set("127.0.0.1/32", false, cx);
        until("the list to be empty", cx, |cx| {
            cx.update(|_, cx| access(cx).is_some_and(|a| a.networks.is_empty()))
        });
        assert_eq!(error(cx), None);
    }
}
