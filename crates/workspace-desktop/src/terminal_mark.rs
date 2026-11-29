//! The title bar's mark while a terminal is open on This Mac, with Stop and its list. It belongs
//! to the window rather than a host's workspace, so it shows on every page and whichever host
//! the window shows.
use super::*;
use crate::terminal_words::{self, Mark, Opened};
use gpui_component::{ActiveTheme, TITLE_BAR_HEIGHT, button::ButtonVariants};
use std::time::Duration;
use ui::{hint, icon};

/// How often the list's minutes are drawn again.
const TICK: Duration = Duration::from_secs(5);
/// Over the page's menus and over dialogs: Stop works whatever else is open.
pub(crate) const ABOVE_ALL: usize = 100;

const HINT: &str = "Stop disconnects the device at once and ends the shell. A program that detached itself or runs under sudo may go on. To stop a device opening new ones, switch its Terminal off in Remote access.";

/// What VoiceOver says of Stop, which by itself names no device.
fn stop_label(open: &[Opened]) -> String {
    match open {
        [one] => format!("Stop the terminal on {}", one.device.text()),
        _ => "Stop a terminal: choose which".into(),
    }
}
fn list_label(mark: &Mark) -> String {
    let device =
        (mark.device.as_ref()).map_or(String::new(), |device| format!(" {}", device.text()));
    format!("{}{device}. Show the list", mark.words)
}

pub(crate) struct TerminalMark {
    listing: bool,
    focus: FocusHandle,
    mark_focus: FocusHandle,
    pub(crate) stop_focus: FocusHandle,
    /// What had the focus before the list opened.
    before: Option<FocusHandle>,
}
impl TerminalMark {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_global_in::<terminal_access::Terminals>(window, |mark, window, cx| {
            if mark.listing && terminal_access::open(cx).is_empty() {
                mark.close(window, cx);
            }
            cx.notify();
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let drawn = this.update(cx, |mark, cx| {
                    if mark.listing {
                        cx.notify();
                    }
                });
                if drawn.is_err() {
                    break;
                }
            }
        })
        .detach();
        let focus = cx.focus_handle();
        // A key may give the focus to something else, such as the terminal pane. Not when a row
        // that had it goes, nor when the window is no longer active: the focus has not moved then.
        cx.on_focus_out(&focus, window, |mark, event, window, cx| {
            let moved = (window.focused(cx)).is_some_and(|now| event.blurred != now);
            if mark.listing && moved {
                mark.close(window, cx);
            }
        })
        .detach();
        Self {
            listing: false,
            focus,
            mark_focus: cx.focus_handle().tab_stop(true),
            stop_focus: cx.focus_handle().tab_stop(true),
            before: None,
        }
    }
    /// The list takes the focus, as every menu does, so a board's web view is not drawn over it.
    fn list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.listing {
            self.before = window.focused(cx);
        }
        self.listing = true;
        window.focus(&self.focus, cx);
        cx.notify();
    }
    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.listing = false;
        let before = self.before.take();
        if self.focus.contains_focused(window, cx) {
            match before {
                Some(before) => window.focus(&before, cx),
                None => window.blur(cx),
            }
        }
        cx.notify();
    }
    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.listing {
            true => self.close(window, cx),
            false => self.list(window, cx),
        }
    }
    /// With one terminal open, Stop ends it; with several it asks which.
    fn stop(&mut self, only: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        match only {
            Some(terminal) => terminal_access::stop(terminal.to_owned(), cx),
            None => self.list(window, cx),
        }
    }
    fn remote_access(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        // Settings shows the window's host, and these are This Mac's. Deferred, because showing
        // another host updates the window this view is in.
        window.defer(cx, |window, cx| {
            select_host(HostChoice::ThisMac, window, cx);
            settings::Settings::open_at_remote_access(cx);
        });
    }

    fn pill(
        &self,
        mark: Mark,
        open: &[Opened],
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let only = match open {
            [one] => Some(one.id().to_owned()),
            _ => None,
        };
        div()
            .id("terminal-mark")
            .debug_selector(|| "terminal-mark".into())
            .occlude()
            // The title bar moves the window on a press; a press here is not for it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .h(px(24.))
            .max_w(px(460.))
            .flex()
            .items_center()
            .gap_2()
            .pl(px(10.))
            .pr(px(3.))
            .rounded_full()
            .bg(p.base)
            .border_1()
            .border_color(p.yellow.opacity(0.5))
            .text_size(px(font::SMALL))
            .text_color(p.yellow)
            .cursor_pointer()
            .child(
                div()
                    .id("list-terminals")
                    .track_focus(&self.mark_focus)
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .role(accesskit::Role::Button)
                    .aria_label(list_label(&mark))
                    .aria_expanded(self.listing)
                    .focus_visible(|d| d.underline())
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("terminal").size(px(14.)).flex_none())
                    .child(div().flex_none().child(mark.words.clone()))
                    .children((mark.device.as_ref()).map(|device| device.label(p)))
                    .on_click(cx.listener(|mark, _, window, cx| {
                        cx.stop_propagation();
                        mark.toggle(window, cx);
                    })),
            )
            .child(
                div()
                    .id("stop-terminals")
                    .debug_selector(|| "stop-terminals".into())
                    .track_focus(&self.stop_focus)
                    // A click leaves the focus where it is, as gpui-component's buttons do:
                    // Escape closes the dialog that has it. Here and on the words.
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .role(accesskit::Role::Button)
                    .aria_label(stop_label(open))
                    .focus_visible(|d| d.underline())
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .rounded_full()
                    .bg(p.red.opacity(0.14))
                    .text_color(p.red)
                    .hover(|d| d.bg(p.red.opacity(0.24)))
                    .child(icon("stop").size(px(11.)))
                    .child("Stop")
                    .on_click(cx.listener(move |mark, _, window, cx| {
                        cx.stop_propagation();
                        mark.stop(only.as_deref(), window, cx);
                    })),
            )
            .on_click(cx.listener(|mark, _, window, cx| mark.toggle(window, cx)))
    }

    fn row(&self, opened: &Opened, p: Palette) -> Div {
        let id = opened.id().to_owned();
        let color = match opened.terminal.summary.attached {
            true => p.yellow,
            false => p.subtle,
        };
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(icon("phone").size(px(18.)).flex_none().text_color(color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(opened.device.label(p))
                    .child(hint(opened.detail(ui::now()), p)),
            )
            .child(
                button(SharedString::from(format!("stop-{id}")))
                    .danger()
                    .xsmall()
                    .label("Stop")
                    .accessibility_label(stop_label(std::slice::from_ref(opened)))
                    .debug_selector({
                        let name = format!("stop-{id}");
                        move || name
                    })
                    .on_click(move |_, _, cx| terminal_access::stop(id.clone(), cx)),
            )
    }

    fn popover(&self, open: &[Opened], p: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("terminal-list")
            .role(accesskit::Role::Dialog)
            .aria_label("Terminals open on this Mac")
            .debug_selector(|| "terminal-list".into())
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|mark, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    mark.close(window, cx);
                }
            }))
            .w(px(420.))
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(p.edge.opacity(edge::HALF))
            .bg(p.surface)
            .shadow_lg()
            .text_size(px(font::TEXT))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Terminals open on this Mac"),
            )
            .children(open.iter().map(|opened| self.row(opened, p)))
            .child(hint(HINT, p))
            .child(
                div().flex().child(
                    button("terminal-remote-access")
                        .debug_selector(|| "terminal-remote-access".into())
                        .ghost()
                        .xsmall()
                        .label("Remote access")
                        .on_click(
                            cx.listener(|mark, _, window, cx| mark.remote_access(window, cx)),
                        ),
                ),
            )
    }
}

impl Render for TerminalMark {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = terminal_access::open(cx);
        let Some(words) = terminal_words::mark(&open) else {
            return div().into_any_element();
        };
        let p = palette(cx.theme().is_dark());
        let list = self.listing.then(|| self.popover(&open, p, cx));
        let mark = div()
            .absolute()
            .top_0()
            .right(px(12.))
            .flex()
            .flex_col()
            .items_end()
            .gap_1()
            .font_family(ui_font())
            .text_color(p.text)
            .child(
                div()
                    .h(TITLE_BAR_HEIGHT)
                    .flex()
                    .items_center()
                    .child(self.pill(words, &open, p, cx)),
            )
            .children(list)
            .when(self.listing, |mark| {
                mark.on_mouse_down_out(cx.listener(|mark, _, window, cx| mark.close(window, cx)))
            });
        deferred(mark).with_priority(ABOVE_ALL).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{list_label, stop_label};
    use crate::terminal_words::{self, tests as words};

    #[test]
    fn voiceover_is_told_which_device_stop_is_for() {
        let mut phone = words::device("e4519b07", "iPhone");
        phone.sessions = vec![words::terminal("1", 10, None)];
        let open = |phone| terminal_words::open_terminals(&words::access(vec![phone]));
        let one = open(phone.clone());
        assert_eq!(stop_label(&one), "Stop the terminal on iPhone (e4519b07)");
        let mark = terminal_words::mark(&one).unwrap();
        let says = "Terminal open on iPhone (e4519b07). Show the list";
        assert_eq!(list_label(&mark), says);
        phone.sessions.push(words::terminal("2", 20, None));
        assert_eq!(stop_label(&open(phone)), "Stop a terminal: choose which");
    }
}
