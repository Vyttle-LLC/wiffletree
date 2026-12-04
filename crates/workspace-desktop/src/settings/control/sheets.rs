//! What Face ID for Control asks over the page, and the recovery code. Nothing here is answered by
//! a key press, and no way out of the code's sheet turns the switch on.
use super::rows::{acts, heading, named_button, row, runs, within_its_line};
use super::*;
use crate::control_words::{Heading, Question, Runs};
use gpui_component::button::{Button, ButtonVariants};

const WIDTH: f32 = 480.;

fn sheet(p: Palette) -> Div {
    div()
        .w(px(WIDTH))
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(p.edge)
        .bg(p.surface)
        .shadow_lg()
}
/// What a sheet holds between its title and its buttons, which are in reach in a low window too.
fn scrolled(id: &'static str, window: &Window) -> Stateful<Div> {
    let room = (window.viewport_size().height - px(320.)).max(px(120.));
    div()
        .id(id)
        .max_h(room)
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_3()
}
fn sheet_title(text: &Heading, p: Palette) -> Div {
    div()
        .flex()
        .text_size(px(font::BODY))
        .child(heading(text, p))
}

impl Settings {
    /// The open question or code, if any.
    pub(in crate::settings) fn control_sheet(
        &self,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        // One that an answer opened after Settings turned to another Mac is not about that Mac.
        if self.driving.remote.is_some() {
            return None;
        }
        let access = self.control.access.as_ref();
        let sheet = match self.control.sheet.as_ref()? {
            Sheet::TurnOn(chosen) => self.turn_on_sheet(access?, chosen, p, window, cx),
            Sheet::StillOff(chosen) => {
                let chosen = chosen.clone();
                self.question_sheet(&words::still_off(), words::CLOSE, p, cx, |act, cx| {
                    let require = move |view: &mut Self, cx: &mut Context<Self>| {
                        view.require_control(chosen.clone(), cx)
                    };
                    act.primary().on_click(self.pressed(cx, require))
                })
            }
            Sheet::Refused(first) => self.refused_sheet(access?, *first, p, cx),
            Sheet::TurnOff => {
                let question = words::turn_off(access?, self.mac());
                self.question_sheet(&question, words::CANCEL, p, cx, |act, cx| {
                    act.danger()
                        .on_click(self.pressed(cx, |view, cx| view.no_longer_require_control(cx)))
                })
            }
            Sheet::Take(take, device) => {
                let (take, named) = (*take, device.clone());
                let question = words::question(take, device);
                self.question_sheet(&question, words::CANCEL, p, cx, |act, cx| {
                    act.danger().on_click(self.pressed(cx, move |view, cx| {
                        view.answer_take(take, named.clone(), cx)
                    }))
                })
            }
            Sheet::NewCode(device) => {
                self.code_sheet(&words::new_code(device), words::CANCEL, device, p, cx)
            }
            Sheet::CodeNotMade(device) => {
                self.code_sheet(&words::code_not_made(device), words::CLOSE, device, p, cx)
            }
            Sheet::Making(device) => sheet(p)
                .child(sheet_title(&words::face_id_for(device), p))
                .child(
                    row()
                        .justify_center()
                        .debug_selector(|| "control-making".into())
                        .child(ui::Spinner::new()),
                ),
            Sheet::Code(device, code) => self.shown_code_sheet(device, code, p, window, cx),
        };
        Some(sheet.debug_selector(|| "control-sheet".into()))
    }

    /// A button of this sheet's alone, so that a press that began before the sheet was drawn, on
    /// whatever was there, is not one of it.
    fn sheet_button(&self, name: String) -> Button {
        let id = format!("{name}-{}", self.control.sheets);
        button(SharedString::from(id)).debug_selector(move || name)
    }
    /// What the button does, for a press that is one.
    pub(super) fn pressed(
        &self,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |view, event, _, cx| {
            if Self::is_press(event) {
                act(view, cx);
            }
        })
    }

    fn close_button(&self, label: &'static str, cx: &mut Context<Self>) -> Button {
        named_button("control-sheet-close")
            .label(label)
            .on_click(cx.listener(|view, _, _, cx| {
                view.control.sheet = None;
                cx.notify();
            }))
    }

    fn question_sheet(
        &self,
        question: &Question,
        close: &'static str,
        p: Palette,
        cx: &mut Context<Self>,
        act: impl FnOnce(Button, &mut Context<Self>) -> Button,
    ) -> Div {
        let button = self
            .sheet_button("control-sheet-act".into())
            .label(question.act)
            .disabled(self.control.busy);
        let act = act(button, cx);
        sheet(p)
            .child(sheet_title(&question.asks, p))
            .child(runs(&question.explains, p))
            .child(acts().child(self.close_button(close, cx)).child(act))
    }

    fn code_sheet(
        &self,
        question: &Question,
        close: &'static str,
        device: &Named,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let device = device.clone();
        self.question_sheet(question, close, p, cx, |act, cx| {
            let make = self.pressed(cx, move |view, cx| {
                view.make_control_code(device.clone(), cx)
            });
            act.primary().on_click(make)
        })
    }

    fn turn_on_sheet(
        &self,
        access: &ControlAccess,
        chosen: &HashSet<String>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let devices = words::choices(access, |id| CodesUnseen::of(id, cx))
            .into_iter()
            .map(|choice| {
                let state = |text: &'static str, name, color| {
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_color(color)
                        .text_size(px(font::SMALL))
                        .child(icon(name).size(px(14.)))
                        .child(text)
                };
                let right = match choice.standing {
                    ControlStanding::FaceId => state(words::FACE_ID, "check", p.green),
                    ControlStanding::NotRequired => state(words::NOT_REQUIRED, "alert", p.yellow),
                    ControlStanding::NoKey => {
                        let exempt = chosen.contains(&choice.device.id);
                        let option = |name: &str, label: &'static str, on: bool, exempts: bool| {
                            let id = choice.device.id.clone();
                            let name = format!("{name}-{id}");
                            let own = format!("{name}-{}", self.control.sheets);
                            segment(SharedString::from(own), label, on)
                                .debug_selector(move || name)
                                .on_click(
                                    self.pressed(cx, move |view, cx| view.choose(&id, exempts, cx)),
                                )
                        };
                        div()
                            .flex()
                            .gap_1()
                            .child(option("control-reads", words::READ_ONLY, !exempt, false))
                            .child(option("control-exempts", words::NOT_REQUIRED, exempt, true))
                    }
                };
                row()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(choice.device.name.label(p))
                            .child(hint(choice.caption, p)),
                    )
                    .child(right)
            });
        let devices: Vec<_> = devices.collect();
        let warnings: Vec<_> = (words::turn_on_warnings(access).iter())
            .map(|said| runs(said, p))
            .collect();
        let chosen = chosen.clone();
        let require = self
            .sheet_button("control-sheet-act".into())
            .primary()
            .label(words::REQUIRE)
            .disabled(self.control.busy)
            .on_click(self.pressed(cx, move |view, cx| view.require_control(chosen.clone(), cx)));
        let body = scrolled("control-turn-on", window)
            .child(hint(words::TURN_ON_CHOOSE, p))
            .child(
                div()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded_lg()
                    .bg(p.base)
                    .children(devices),
            )
            .children(warnings);
        sheet(p)
            .child(sheet_title(&Heading::plain(words::TURN_ON), p))
            .child(body)
            .child(
                acts()
                    .child(self.close_button(words::CANCEL, cx))
                    .child(require),
            )
    }
    fn choose(&mut self, device: &str, exempts: bool, cx: &mut Context<Self>) {
        if let Some(Sheet::TurnOn(chosen)) = &mut self.control.sheet {
            match exempts {
                true => chosen.insert(device.into()),
                false => chosen.remove(device),
            };
            cx.notify();
        }
    }

    /// The last key or code went between drawing the switch and the click.
    fn refused_sheet(
        &self,
        access: &ControlAccess,
        first: NeedsFirst,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let device = match first {
            NeedsFirst::RecoveryCode => {
                let lacking = words::WithoutCode::of(access);
                lacking.first().cloned()
            }
            NeedsFirst::FaceId => match words::shown(access, self.mac()) {
                words::Shown::Next(words::Next::SetUp(devices)) => devices.first().cloned(),
                _ => None,
            },
        };
        let next = device.map(|device| {
            within_its_line(self.sheet_button("control-sheet-act".into()))
                .primary()
                .label(first.label(&device))
                .on_click(self.pressed(cx, move |view, cx| {
                    view.control.sheet = None;
                    match first {
                        NeedsFirst::RecoveryCode => view.make_control_code(device.clone(), cx),
                        NeedsFirst::FaceId => view.open_control_code(device.id.clone(), cx),
                    }
                }))
        });
        sheet(p)
            .child(sheet_title(&Heading::plain(first.title()), p))
            .child(hint(words::REFUSED_AT_THE_CLICK, p))
            .child(
                acts()
                    .flex_wrap()
                    .child(self.close_button(words::CANCEL, cx))
                    .children(next),
            )
    }

    /// The recovery code, shown this once. What drives the window can capture it, and then the
    /// code is not drawn.
    fn shown_code_sheet(
        &self,
        device: &Named,
        code: &ControlCode,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let code = match automation::listening() {
            true => div().child(hint(words::HIDDEN, p)),
            false => div()
                .debug_selector(|| "control-code-drawn".into())
                .font_family(mono_font())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(20.))
                .line_height(relative(1.5))
                // Its own lines, and no element of it has an id: text with one is told to
                // whatever reads the screen aloud.
                .children(words::code_lines(&code.code).map(|line| div().child(line))),
        };
        let name = format!("control-saved-code-{}", device.id);
        let saved = match self.code_was_read(cx) {
            true => {
                let saved = self.pressed(cx, |view, cx| view.saved_control_code(cx));
                self.sheet_button(name).primary().on_click(saved)
            }
            // Another button than the one to come, so that no press of it is that one's.
            false => button("control-code-unread")
                .debug_selector(move || name)
                .disabled(true),
        };
        let keep: [Runs; 3] = words::keep_code();
        sheet(p)
            .child(sheet_title(&words::save_code(device), p))
            .child(
                scrolled("control-code-words", window)
                    .child(hint(words::CODE_IS_FOR, p))
                    .child(div().p_3().rounded_lg().bg(p.base).child(code))
                    .children(keep.iter().map(|said| runs(said, p))),
            )
            .child(acts().child(saved.label(words::SAVED_IT)))
    }
}
