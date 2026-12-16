//! The cards of Face ID for Control: setting a device up, the switch, recovery codes, what was not
//! saved, and what this Mac did not allow.
use super::rows::{
    acts, device_button, heading, marked, named_button, row, runs, text_over_button, warned,
    within_its_line,
};
use super::*;
use crate::control_words::{Act, Codes, Heading, Next, Shown, WithoutCode};
use gpui_component::{
    button::{Button, ButtonVariants},
    switch::Switch,
};

fn title(text: &'static str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// A card's title beside its icon, with the device it names.
fn device_title(name: &'static str, color: Hsla, text: &Heading, p: Palette) -> Div {
    row()
        .child(icon(name).size(px(18.)).flex_none().text_color(color))
        .child(heading(text, p))
}

impl Settings {
    /// Remote access is on, and the host has not read its own key.
    pub(in crate::settings) fn key_unread(&self) -> bool {
        self.mac().key_unread
    }
    /// What remote access shows then, in place of its switch and error.
    pub(in crate::settings) fn key_unread_card(&self, switch: Switch, p: Palette) -> Div {
        marked(p.yellow, p)
            .debug_selector(|| "control-key-unread".into())
            .child(row().child(title(words::REMOTE_TITLE)).child(switch))
            .child(warned(&words::key_unread(), p))
    }

    /// The codes shown, the requests that wait, what was just allowed or refused, and the last
    /// error.
    pub(in crate::settings) fn control_setup_cards(
        &self,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let mut cards = vec![];
        self.control.standing.next_frame();
        if let Some(access) = self.control.access.clone() {
            let drawn = access.available && self.mac().sets_up(&access);
            for device in access.devices.iter().filter(|_| drawn) {
                cards.extend(self.setup_card(device, p, cx));
            }
        }
        cards.extend(self.allowed_card(p, cx));
        cards.extend(self.refused_card(p, cx));
        cards.extend(self.control.error.clone().map(|error| {
            hint(error, p)
                .text_color(p.red)
                .debug_selector(|| "control-error".into())
        }));
        cards
    }

    fn setup_card(
        &self,
        device: &ControlDevice,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if let Some(request) = device.setup.as_ref()?.request.as_ref() {
            return Some(match self.control.asks(request) {
                RequestAsks::Waiting(left) => self.waiting_card(device, request, left, p, cx),
                RequestAsks::Question => self.control_request_card(device, request, p, cx),
                RequestAsks::Decline => self.another_key_card(device, request, p, cx),
            });
        }
        let code = self.control.code_for(device, ui::now())?;
        Some(self.control_code_card(device, code, p, cx))
    }

    fn control_code_card(
        &self,
        device: &ControlDevice,
        qr: &PhoneQr,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let named = Named::of(device);
        let host = self.host_shown();
        let left = super::super::remote_access::time_left(qr.expires_at, ui::now());
        let (again, cancel) = (named.id.clone(), named.id.clone());
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                hint(words::SCAN, p)
                    .text_color(p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(hint(words::scan_where(&host), p))
            .child(hint(words::OWN_SCREEN, p));
        marked(p.accent, p)
            .debug_selector(|| "control-code".into())
            .child(
                device_title("face-id", p.accent, &words::set_up_title(&named), p)
                    .child(hint(left, p)),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(super::super::remote_access::secret_qr(qr, p))
                    .child(text),
            )
            .children((device.key_id.is_some()).then(|| {
                warned(&words::replaces(), p).debug_selector(|| "control-replaces".into())
            }))
            .child(hint(words::CANNOT_TELL, p))
            .child(
                acts()
                    .child(
                        device_button("control-new-code", &named.id)
                            .label(words::NEW_CODE)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.open_control_code(again.clone(), cx)
                            })),
                    )
                    .child(
                        device_button("control-cancel", &named.id)
                            .label(words::CANCEL)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.control.qr = None;
                                // Sent whatever else is on its way: the code is not drawn now.
                                let close = ask::control_enroll_close(cancel.clone());
                                view.ask_control(close, cx, |view, result, cx| {
                                    view.control.error =
                                        result.err().map(|error| words::sentence(&error));
                                    cx.notify();
                                });
                            })),
                    ),
            )
    }

    fn decline_button(
        &self,
        device: &ControlDevice,
        request: &TerminalRequest,
        cx: &mut Context<Self>,
    ) -> Button {
        let (id, key) = (device.device_id.clone(), request.key_id.clone());
        device_button("control-decline", &device.device_id)
            .label(words::DECLINE)
            .disabled(self.control.busy)
            .on_click(self.pressed(cx, move |view, cx| {
                view.decline_control(id.clone(), key.clone(), cx)
            }))
    }

    fn remove_button(&self, label: &'static str, named: &Named, cx: &mut Context<Self>) -> Button {
        let device = named.clone();
        device_button("control-remove", &named.id)
            .danger()
            .label(label)
            .disabled(self.control.busy)
            .on_click(self.pressed(cx, move |view, cx| view.remove_named(device.clone(), cx)))
    }

    /// The request has only just come, so nothing is asked yet.
    fn waiting_card(
        &self,
        device: &ControlDevice,
        request: &TerminalRequest,
        left: i64,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let text = words::code_used(&Named::of(device));
        marked(p.yellow, p)
            .debug_selector(|| "control-waiting".into())
            .child(device_title("face-id", p.accent, &text, p))
            .child(hint(words::wait(left), p))
            .child(acts().child(self.decline_button(device, request, cx)))
    }

    pub(super) fn control_request_card(
        &self,
        device: &ControlDevice,
        request: &TerminalRequest,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let named = Named::of(device);
        let host = self.host_shown();
        let asks = words::what_does_it_say(&named);
        let (id, key) = (named.id.clone(), request.key_id.clone());
        let (name, label) = (format!("control-allow-{id}"), words::allow(&host));
        let busy = self.control.busy;
        let allow = self.standing_allow(
            name,
            format!("{id} {key}"),
            |view| &view.control.standing,
            move |allow| allow.label(label).disabled(busy),
            move |view, cx| view.allow_control(id.clone(), key.clone(), cx),
            cx,
        );
        let says = words::phone_says(&host);
        marked(p.yellow, p)
            .debug_selector(|| "control-request".into())
            .child(device_title("face-id", p.accent, &asks, p))
            .children(says.iter().map(|said| runs(said, p)))
            .child(hint(words::used(request, ui::now()), p))
            .child(
                row()
                    .flex_wrap()
                    .justify_end()
                    .child(self.remove_button(words::REMOVE_IPHONE, &named, cx))
                    .child(div().flex_1())
                    .child(self.decline_button(device, request, cx))
                    .child(within_its_line(allow)),
            )
    }

    fn another_key_card(
        &self,
        device: &ControlDevice,
        request: &TerminalRequest,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let named = Named::of(device);
        let text = words::another_key_title(&named);
        marked(p.yellow, p)
            .debug_selector(|| "control-another-key".into())
            .child(device_title("alert", p.yellow, &text, p))
            .child(hint(words::another_key(), p))
            .child(
                acts()
                    .child(self.remove_button(words::REMOVE_IPHONE, &named, cx))
                    .child(self.decline_button(device, request, cx).primary()),
            )
    }

    /// An Allow that takes a press only once it has stood where it is for `READ_FIRST`, as the
    /// request `standing` names, and only a click: no key reaches it, and it is not the default.
    /// `shown` gives it its label and the rest of its look.
    pub(in crate::settings) fn standing_allow(
        &self,
        name: String,
        standing: String,
        of: fn(&Self) -> &Standing,
        shown: impl FnOnce(Button) -> Button,
        allow: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let stood = Self::stood(of(self), &standing, cx);
        // Each stand has a button of its own, so that a press belongs to the one it began in.
        let button = shown(
            button(SharedString::from(match stood {
                Some(stand) => format!("{name}-{stand}"),
                None => format!("{name}-waits"),
            }))
            .debug_selector(move || name)
            .tab_stop(false),
        );
        let button = match stood {
            None => button.disabled(true),
            Some(_) => {
                let key_of_stand = standing.clone();
                button.on_click(cx.listener(move |view, event, _, cx| {
                    let stands = Self::stood(of(view), &key_of_stand, cx) == stood;
                    let clicked = matches!(event, ClickEvent::Mouse(_)) && Self::is_press(event);
                    // One that brought the window to the front is meant for that.
                    if clicked && stands && !event.first_focus() {
                        allow(view, cx);
                    }
                }))
            }
        };
        standing::measured(standing, READ_FIRST, self.dialog.clone(), button, of, cx)
    }

    /// Which stand of Allow's it is, once it has stood long enough to take a press.
    fn stood(standing: &Standing, key: &str, cx: &App) -> Option<u64> {
        standing.stood(key, READ_FIRST, cx.background_executor().now())
    }

    /// A key was allowed here and has no recovery code yet.
    fn allowed_card(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let device = self.control.device(self.control.allowed.as_ref()?)?;
        let named = Named::of(device);
        let text = words::is_set_up(&named);
        let label = Act::MakeCode.label().into();
        let make = self.code_button("control-next-code", label, &named, cx);
        Some(
            marked(p.accent, p)
                .debug_selector(|| "control-allowed".into())
                .child(device_title("check", p.green, &text, p))
                .child(
                    row()
                        .child(hint(words::NEXT_CODE, p).flex_1().min_w_0())
                        .child(make.primary()),
                ),
        )
    }

    fn refused_card(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let refused = self.control.refused.as_ref()?;
        let answer = match refused.new_code.clone() {
            Some(device) => named_button("control-show-new-code")
                .label(words::SHOW_NEW_CODE)
                .on_click(
                    cx.listener(move |view, _, _, cx| view.open_control_code(device.clone(), cx)),
                ),
            None => named_button("control-close")
                .label(words::CLOSE)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.control.refused = None;
                    cx.notify();
                })),
        };
        Some(
            marked(p.yellow, p)
                .debug_selector(|| "control-refused".into())
                .child(device_title("alert", p.yellow, &refused.title, p))
                .child(hint(refused.words.clone(), p))
                .child(acts().child(answer)),
        )
    }

    fn code_button(
        &self,
        name: &str,
        label: String,
        device: &Named,
        cx: &mut Context<Self>,
    ) -> Button {
        let named = device.clone();
        device_button(name, &device.id)
            .label(label)
            .disabled(self.control.busy)
            .on_click(cx.listener(move |view, _, _, cx| view.act(Act::MakeCode, named.clone(), cx)))
    }
    fn set_up_button(
        &self,
        name: &str,
        label: String,
        device: &Named,
        cx: &mut Context<Self>,
    ) -> Button {
        let named = device.clone();
        device_button(name, &device.id)
            .label(label)
            .disabled(self.control.opening.is_some())
            .on_click(cx.listener(move |view, _, _, cx| view.act(Act::SetUp, named.clone(), cx)))
    }

    pub(super) fn shown_switch(&self) -> Shown {
        let access = self.control.access.as_ref();
        access.map_or(Shown::Nothing, |access| words::shown(access, self.mac()))
    }
    pub(super) fn shown_codes(&self) -> Codes {
        let access = self.control.access.as_ref();
        access.map_or(Codes::AllMade, |access| words::codes(access, self.mac()))
    }
    /// On, with nothing to say of any device's code or exemption: what it does not stop and who
    /// needs no face have the room.
    fn all_well(&self) -> bool {
        self.shown_switch() == Shown::On
            && (self.control.access.as_ref()).is_some_and(|access| access.available)
            && self.shown_codes() == Codes::AllMade
            && self.control.exempt_unsaved.is_empty()
    }

    fn switch_row(&self, on: bool, cx: &mut Context<Self>) -> Div {
        let switch = Switch::new("control-required")
            .checked(on)
            .disabled(self.control.busy)
            .on_click(cx.listener(move |view, _: &bool, _, cx| view.switch_clicked(on, cx)));
        let switch = div()
            .debug_selector(move || format!("control-switch-{}", if on { "on" } else { "off" }))
            .child(switch);
        row().child(title(words::TITLE)).child(switch)
    }
    /// The switch was clicked as it was drawn: `on` or off.
    fn switch_clicked(&mut self, on: bool, cx: &mut Context<Self>) {
        self.control.show(match on {
            true => Sheet::TurnOff,
            false => Sheet::TurnOn(HashSet::new()),
        });
        cx.notify();
    }
    fn off_row(&self, p: Palette) -> Div {
        row()
            .debug_selector(|| "control-switch-off-word".into())
            .child(title(words::TITLE))
            .child(hint(words::OFF_WORD, p))
    }

    /// The switch, or what stands in its place.
    pub(in crate::settings) fn control_switch_card(
        &self,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let access = self.control.access.clone()?;
        let card = match self.shown_switch() {
            Shown::Nothing => return None,
            Shown::On => card(p)
                .child(self.switch_row(true, cx))
                .child(hint(words::ON, p))
                .children(self.all_well().then(|| runs(&words::what_it_stops(), p))),
            Shown::OnBecause(problem) => {
                let mac = self.mac();
                let reachable = mac.may_be_reached();
                marked(p.yellow, p)
                    .child(self.switch_row(true, cx))
                    .child(
                        warned(&words::on_because(problem), p)
                            .debug_selector(|| "control-problem".into()),
                    )
                    .child(hint(words::what_works(reachable), p))
                    .child(hint(words::turn_it_off(problem, access.available), p))
            }
            Shown::Off => card(p)
                .child(self.switch_row(false, cx))
                .child(hint(words::OFF, p))
                .child(runs(&words::what_it_stops(), p)),
            Shown::Next(next) => {
                let card = card(p).child(self.off_row(p));
                self.next_step(card, &next, true, p, cx)
            }
            Shown::Unavailable => card(p)
                .child(self.off_row(p))
                .child(hint(words::CANNOT_TURN_ON, p)),
            Shown::OffForNow {
                switch,
                retry,
                next,
            } => {
                let row_of_it = match switch {
                    true => self.switch_row(false, cx),
                    false => self.off_row(p),
                };
                let again = retry.then(|| {
                    let save = named_button("control-save-off")
                        .primary()
                        .label(words::SAVE_AS_OFF)
                        .disabled(self.control.busy)
                        .on_click(cx.listener(|view, _, _, cx| view.no_longer_require_control(cx)));
                    row()
                        .child(hint(words::RETRY, p).flex_1().min_w_0())
                        .child(save)
                });
                let card = marked(p.yellow, p)
                    .child(row_of_it)
                    .child(
                        warned(&words::off_for_now(), p)
                            .debug_selector(|| "control-off-for-now".into()),
                    )
                    .children(again);
                match next {
                    // Saving the off comes first.
                    Some(next) => self.next_step(card, &next, false, p, cx),
                    None => card,
                }
            }
        };
        Some(card.debug_selector(|| "control-required-card".into()))
    }

    /// What has to be done before the switch can go on.
    fn next_step(
        &self,
        card: Div,
        next: &Next,
        primary: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let first = |button: Button| match primary {
            true => button.primary(),
            false => button,
        };
        match next {
            Next::RemoteAccess => card.child(
                hint(words::REMOTE_ACCESS_THEN, p).debug_selector(|| "control-remote-first".into()),
            ),
            Next::SetUp(devices) => {
                let line = text_over_button(NeedsFirst::FaceId.title());
                let line = match devices.as_slice() {
                    [] => line,
                    [one] => {
                        let label = NeedsFirst::FaceId.label(one);
                        let set_up = self.set_up_button("control-first", label, one, cx);
                        line.child(first(within_its_line(set_up)))
                    }
                    _ => line.child(
                        first(named_button("control-choose"))
                            .label(words::CHOOSE_DEVICE)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.control.choosing = !view.control.choosing;
                                cx.notify();
                            })),
                    ),
                };
                let choosing = self.control.choosing && devices.len() > 1;
                let each: Vec<_> = (devices.iter().filter(|_| choosing))
                    .map(|device| {
                        row()
                            .child(device.name.label(p).flex_1())
                            .child(self.set_up_button(
                                "control-first",
                                Act::SetUp.label().into(),
                                device,
                                cx,
                            ))
                    })
                    .collect();
                card.child(line).children(each)
            }
            Next::MakeCode(WithoutCode { by_face, exempt }) => {
                let buttons: Vec<_> = (by_face.iter().enumerate())
                    .map(|(at, device)| {
                        let label = NeedsFirst::RecoveryCode.label(device);
                        let make = self.code_button("control-first-code", label, device, cx);
                        if at == 0 { first(make) } else { make }
                    })
                    .collect();
                let exempt: Vec<_> = (exempt.iter())
                    .map(|device| {
                        self.code_line(&words::needs_no_face(device), device, false, p, cx)
                    })
                    .collect();
                card.child(text_over_button(NeedsFirst::RecoveryCode.title()).child(
                    within_its_line(div().flex().flex_col().gap_1().children(buttons)),
                ))
                .children(exempt)
            }
        }
    }

    /// What is said of a device's recovery code, with the button that makes one.
    fn code_line(
        &self,
        said: &words::Runs,
        device: &Named,
        primary: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let make = self.code_button(
            "control-line-code",
            Act::MakeCode.label().into(),
            device,
            cx,
        );
        row()
            .child(runs(said, p).flex_1().min_w_0())
            .child(if primary { make.primary() } else { make })
    }

    /// The devices that lack a recovery code while the switch is on.
    pub(in crate::settings) fn control_code_cards(
        &self,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        match self.shown_codes() {
            Codes::AllMade => vec![],
            Codes::Lacking(WithoutCode { by_face, exempt }) => {
                let all = (by_face.iter().map(|device| (device, false)))
                    .chain(exempt.iter().map(|device| (device, true)));
                all.map(|(device, exempt)| {
                    let said = words::no_code(device, exempt);
                    marked(p.yellow, p)
                        .debug_selector(|| "control-no-code".into())
                        .child(self.code_line(&said, device, !exempt, p, cx))
                })
                .collect()
            }
            Codes::None { lacking, set_up } => {
                let WithoutCode { by_face, exempt } = &lacking;
                let all = (by_face.iter().map(|device| (device, false)))
                    .chain(exempt.iter().map(|device| (device, true)));
                let mut card = marked(p.yellow, p)
                    .debug_selector(|| "control-no-codes".into())
                    .child(title(words::NO_CODE_TITLE))
                    .child(hint(words::NO_CODE, p));
                for (device, exempt) in all {
                    let said = words::none_has_code(device, exempt);
                    card = card.child(self.code_line(&said, device, false, p, cx));
                }
                for device in &set_up {
                    let label = Act::SetUp.label().into();
                    card = card.child(
                        row()
                            .child(device.name.label(p).flex_1())
                            .child(self.set_up_button("control-first", label, device, cx)),
                    );
                }
                vec![card]
            }
        }
    }

    /// Who has Control with no face, below the devices.
    pub(in crate::settings) fn control_exempt_card(&self, p: Palette) -> Option<Div> {
        let access = self.control.access.as_ref().filter(|_| self.all_well())?;
        let said = words::exempt_devices(access)?;
        Some(
            marked(p.yellow, p)
                .debug_selector(|| "control-exempt-devices".into())
                .child(runs(&said, p)),
        )
    }

    /// What was taken away and holds only until the host restarts.
    pub(in crate::settings) fn control_unsaved_cards(
        &self,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let cards = self.unsaved().into_iter().map(|(device, what)| {
            let again = device_button(what.name(), &device.id)
                .label(what.again())
                .disabled(self.control.busy)
                .on_click(cx.listener({
                    let device = device.clone();
                    move |view, _, _, cx| view.take_again(device.clone(), what, cx)
                }));
            let again = match what {
                Unsaved::Remove { .. } => again.danger(),
                _ => again.primary(),
            };
            let remove = (what.remove()).map(|label| self.remove_button(label, &device, cx));
            let name = format!("control-unsaved-{}", device.id);
            marked(p.yellow, p)
                .debug_selector(move || name)
                .child(heading(&what.title(&device), p))
                .children(what.lines().into_iter().map(|line| hint(line, p)))
                .child(acts().children(remove).child(again))
        });
        cards.collect()
    }
    /// What the host says it denies, one for each card.
    pub(super) fn unsaved(&self) -> Vec<(Named, Unsaved)> {
        let access = self.control.access.as_ref();
        let devices = access.map_or(&[][..], |access| &access.devices);
        let of_device = devices.iter().flat_map(|device| {
            // One whose row is gone has no level.
            let paired = self.is_paired(&device.device_id);
            let view_only = paired && device.level == AccessLevel::ViewOnly;
            let cards = Unsaved::of(&device.not_saved, view_only).into_iter();
            cards.map(|what| (Named::of(device), what))
        });
        of_device.collect()
    }
    fn is_paired(&self, id: &str) -> bool {
        let remote = self.remote.as_ref();
        let devices = remote.map_or(&[][..], |remote| &remote.devices);
        devices.iter().any(|device| device.id == id)
    }
    fn take_again(&mut self, device: Named, what: Unsaved, cx: &mut Context<Self>) {
        match what {
            Unsaved::Forget => self.forget_control(device, cx),
            Unsaved::ViewOnly { .. } | Unsaved::Kept { .. } => self.lower_device(device, cx),
            Unsaved::Remove { .. } => self.remove_device(device, cx),
            Unsaved::Exemption => self.require_again(device, cx),
        }
    }

    /// What the store holds that this Mac did not allow.
    pub(in crate::settings) fn control_not_allowed_card(
        &self,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let access = self.control.access.as_ref()?;
        if access.not_allowed.is_empty() && access.not_allowed_more == 0 {
            return None;
        }
        let rows = access.not_allowed.iter().map(|found| {
            let device = Named {
                id: found.device_id.clone(),
                name: ShownName::of(&found.device_name, &found.short_id),
            };
            let id = found.id.clone();
            let remove = device_button("control-remove-not-allowed", &found.id)
                .danger()
                .label(words::REMOVE)
                .disabled(self.control.busy)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.remove_control_not_allowed(id.clone(), cx)
                }));
            row()
                .child(heading(&words::face_id_for(&device), p).font_weight(FontWeight::NORMAL))
                .children((!self.is_paired(&found.device_id)).then(|| hint(words::NOT_PAIRED, p)))
                .child(remove)
        });
        let rows: Vec<_> = rows.collect();
        Some(
            marked(p.yellow, p)
                .debug_selector(|| "control-not-allowed".into())
                .child(title(words::NOT_ALLOWED_TITLE))
                .child(hint(words::NOT_ALLOWED, p))
                .children(rows)
                .children(
                    words::more_not_allowed(access.not_allowed_more).map(|more| {
                        hint(more, p).debug_selector(|| "control-not-allowed-more".into())
                    }),
                ),
        )
    }
}
