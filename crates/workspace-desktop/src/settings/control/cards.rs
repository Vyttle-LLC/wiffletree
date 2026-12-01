//! The cards of Face ID for Control: setting a device up, the switch, recovery codes, what was not
//! saved, and what this Mac did not allow.
use super::rows::{acts, device_button, heading, marked, named_button, row, runs, warned};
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
                hint("Scan this with that iPhone", p)
                    .text_color(p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(hint(words::scan_where(&host), p))
            .child(hint(words::OWN_SCREEN, p));
        marked(p.accent, p)
            .debug_selector(|| "control-code".into())
            .child(
                device_title(
                    "face-id",
                    p.accent,
                    &Heading::of("Set up Face ID for ", &named, ""),
                    p,
                )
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
                            .label("New code")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.open_control_code(again.clone(), cx)
                            })),
                    )
                    .child(
                        device_button("control-cancel", &named.id)
                            .label("Cancel")
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.control.qr = None;
                                let close = ask::control_enroll_close(cancel.clone());
                                view.change_control(close, cx, |view, result, _| {
                                    view.control.error =
                                        result.err().map(|error| words::sentence(&error));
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
            .label("Decline")
            .disabled(self.control.busy)
            .on_click(
                cx.listener(move |view, _, _, cx| {
                    view.decline_control(id.clone(), key.clone(), cx)
                }),
            )
    }

    fn remove_button(&self, label: &'static str, named: &Named, cx: &mut Context<Self>) -> Button {
        let device = named.clone();
        device_button("control-remove", &named.id)
            .danger()
            .label(label)
            .disabled(self.control.busy)
            .on_click(cx.listener(move |view, _, _, cx| view.remove_named(device.clone(), cx)))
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
        let text = Heading::of("The code was used for ", &Named::of(device), "");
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
        let asks = Heading::of(
            "The code was used for ",
            &named,
            ". What does the iPhone in your hand say?",
        );
        let (id, key) = (named.id.clone(), request.key_id.clone());
        // Only a click allows: no key reaches it, and it is not the default.
        let allow = device_button("control-allow", &named.id)
            .label(format!("It says {host} has its key, Allow"))
            .tab_stop(false)
            .disabled(self.control.busy)
            .on_click(cx.listener(move |view, event, _, cx| {
                if matches!(event, ClickEvent::Mouse(_)) {
                    view.allow_control(id.clone(), key.clone(), cx);
                }
            }));
        let says = words::phone_says(&host);
        marked(p.yellow, p)
            .debug_selector(|| "control-request".into())
            .child(device_title("face-id", p.accent, &asks, p))
            .children(says.iter().map(|said| runs(said, p)))
            .child(hint(words::used(request, ui::now()), p))
            .child(
                row()
                    .child(self.remove_button("Remove this iPhone…", &named, cx))
                    .child(div().flex_1())
                    .child(self.decline_button(device, request, cx))
                    .child(allow),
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
        let text = Heading::of("Another key was offered with the code for ", &named, "");
        marked(p.yellow, p)
            .debug_selector(|| "control-another-key".into())
            .child(device_title("alert", p.yellow, &text, p))
            .child(hint(words::another_key(), p))
            .child(
                acts()
                    .child(self.remove_button("Remove this iPhone…", &named, cx))
                    .child(self.decline_button(device, request, cx).primary()),
            )
    }

    /// A key was allowed here and has no recovery code yet.
    fn allowed_card(&self, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let device = self.control.device(self.control.allowed.as_ref()?)?;
        let named = Named::of(device);
        let text = Heading::of("Face ID is set up for ", &named, "");
        let make = self.code_button(
            "control-next-code",
            "Make a recovery code…".into(),
            &named,
            cx,
        );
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
                .label("Show a new code")
                .on_click(
                    cx.listener(move |view, _, _, cx| view.open_control_code(device.clone(), cx)),
                ),
            None => named_button("control-close")
                .label("Close")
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
        access.map_or(Shown::Nothing, |access| {
            words::shown(access, self.mac(), &self.control.denied())
        })
    }
    pub(super) fn shown_codes(&self) -> Codes {
        let access = self.control.access.as_ref();
        access.map_or(Codes::AllMade, |access| {
            words::codes(access, self.mac(), &self.control.denied())
        })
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
    pub(super) fn switch_clicked(&mut self, on: bool, cx: &mut Context<Self>) {
        self.control.sheet = Some(match on {
            true => Sheet::TurnOff,
            false => Sheet::TurnOn(HashSet::new()),
        });
        cx.notify();
    }
    fn off_row(&self, p: Palette) -> Div {
        row()
            .debug_selector(|| "control-switch-off-word".into())
            .child(title(words::TITLE))
            .child(hint("Off", p))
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
                let reachable = mac.remote_on && !mac.key_unread;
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
                self.next_step(card, &next, p, cx)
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
                        .label("Try to save it as off")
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
                    Some(next) => self.next_step(card, &next, p, cx),
                    None => card,
                }
            }
        };
        Some(card.debug_selector(|| "control-required-card".into()))
    }

    /// What has to be done before the switch can go on.
    fn next_step(&self, card: Div, next: &Next, p: Palette, cx: &mut Context<Self>) -> Div {
        let line = |text: &'static str| row().child(div().flex_1().min_w_0().child(text));
        match next {
            Next::RemoteAccess => card.child(
                hint(words::REMOTE_ACCESS_THEN, p).debug_selector(|| "control-remote-first".into()),
            ),
            Next::SetUp(devices) => {
                let line = line(FACE_ID_FIRST);
                let line = match devices.as_slice() {
                    [] => line,
                    [one] => line.child(
                        self.set_up_button(
                            "control-first",
                            format!("Set up {}…", one.text()),
                            one,
                            cx,
                        )
                        .primary(),
                    ),
                    _ => line.child(
                        named_button("control-choose")
                            .primary()
                            .label("Choose a device…")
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
                        let label = format!("Make one for {}…", device.text());
                        let make = self.code_button("control-first-code", label, device, cx);
                        if at == 0 { make.primary() } else { make }
                    })
                    .collect();
                let exempt: Vec<_> = (exempt.iter())
                    .map(|device| {
                        self.code_line(&words::needs_no_face(device), device, false, p, cx)
                    })
                    .collect();
                card.child(
                    line(RECOVERY_CODE_FIRST)
                        .child(div().flex().flex_col().gap_1().children(buttons)),
                )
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
        let cards = self.control.unsaved.iter().map(|unsaved| {
            let (device, what) = (unsaved.device.clone(), unsaved.what);
            let again = device_button("control-again", &device.id)
                .label(what.again())
                .disabled(self.control.busy)
                .on_click(cx.listener({
                    let device = device.clone();
                    move |view, _, _, cx| view.take_again(device.clone(), what, cx)
                }));
            let again = match what {
                Unsaved::Remove => again.danger(),
                _ => again.primary(),
            };
            let remove = (what.remove()).map(|label| self.remove_button(label, &device, cx));
            let name = format!("control-unsaved-{}", device.id);
            marked(p.yellow, p)
                .debug_selector(move || name)
                .child(heading(&what.title(&device), p))
                .children(what.lines().map(|line| hint(line, p)))
                .child(acts().children(remove).child(again))
        });
        let cards: Vec<_> = cards.collect();
        let noted = self.control.noted.iter().map(|device| {
            let (require, forget) = (device.clone(), device.clone());
            let name = format!("control-noted-{}", device.id);
            marked(p.yellow, p)
                .debug_selector(move || name)
                .child(hint(words::noted_not_saved(device), p))
                .child(
                    acts()
                        .child(self.remove_button("Remove this device…", device, cx))
                        .child(
                            device_button("control-require-noted", &device.id)
                                .label("Require it again")
                                .disabled(self.control.busy)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.require_again(require.clone(), cx)
                                })),
                        )
                        // It may be an ended exemption's, whose key is still to be kept.
                        .child(
                            device_button("control-forget-noted", &device.id)
                                .label(Act::Forget.label())
                                .disabled(self.control.busy)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.ask_first(Take::Forget, forget.clone(), cx)
                                })),
                        ),
                )
        });
        cards.into_iter().chain(noted).collect()
    }
    fn take_again(&mut self, device: Named, what: Unsaved, cx: &mut Context<Self>) {
        match what {
            Unsaved::Forget => self.forget_control(device, cx),
            Unsaved::ViewOnly | Unsaved::KeyKept => self.take_device(device, Unsaved::ViewOnly, cx),
            Unsaved::Remove => self.take_device(device, Unsaved::Remove, cx),
            Unsaved::Exemption { .. } => self.require_again(device, cx),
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
        let paired = |id: &str| {
            let devices = self
                .remote
                .as_ref()
                .map_or(&[][..], |remote| &remote.devices);
            devices.iter().any(|device| device.id == id)
        };
        let rows = access.not_allowed.iter().map(|found| {
            let device = Named {
                id: found.device_id.clone(),
                name: ShownName::of(&found.device_name, &found.short_id),
            };
            let id = found.id.clone();
            let remove = device_button("control-remove-not-allowed", &found.id)
                .danger()
                .label("Remove")
                .disabled(self.control.busy)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.remove_control_not_allowed(id.clone(), cx)
                }));
            row()
                .child(
                    heading(&Heading::of("Face ID for ", &device, ""), p)
                        .font_weight(FontWeight::NORMAL),
                )
                .children((!paired(&found.device_id)).then(|| hint("Not paired", p)))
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
