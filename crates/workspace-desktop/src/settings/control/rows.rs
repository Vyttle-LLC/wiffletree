//! The paired devices' Face ID column, and what is drawn the same in every part of Face ID for
//! Control.
use super::*;
use crate::control_words::{Act, Around, Cell, Heading, Line, Runs, Tone};
use gpui_component::button::{Button, ButtonVariants};

/// Text whose bold parts are in the text color, the rest in hint text.
pub(in crate::settings) fn runs(parts: &Runs, p: Palette) -> Div {
    let style = HighlightStyle {
        font_weight: Some(FontWeight::SEMIBOLD),
        color: Some(p.text),
        ..Default::default()
    };
    let (text, bold) = words::joined(parts);
    let text = StyledText::new(text).with_highlights(bold.into_iter().map(|range| (range, style)));
    div()
        .text_size(px(font::SMALL))
        .line_height(relative(1.5))
        .text_color(p.subtle)
        .child(text)
}

/// A title whose device's id is in hint text.
pub(super) fn heading(heading: &Heading, p: Palette) -> Div {
    let (text, id) = heading.text();
    let style = HighlightStyle {
        font_weight: Some(FontWeight::NORMAL),
        color: Some(p.subtle),
        ..Default::default()
    };
    let marks = (!id.is_empty()).then_some((id, style));
    div()
        .flex_1()
        .min_w_0()
        .font_weight(FontWeight::SEMIBOLD)
        .child(StyledText::new(text).with_highlights(marks))
}

/// What deserves a look.
pub(super) fn warned(parts: &Runs, p: Palette) -> Div {
    div()
        .flex()
        .items_start()
        .gap_2()
        .child(
            icon("alert")
                .size(px(16.))
                .mt(px(2.))
                .flex_none()
                .text_color(p.yellow),
        )
        .child(runs(parts, p).flex_1().min_w_0())
}

/// A card with a mark on its left side in `color`.
pub(super) fn marked(color: Hsla, p: Palette) -> Div {
    card(p).border_l_2().border_color(color.opacity(edge::HALF))
}

pub(super) fn row() -> Div {
    div().flex().items_center().gap_3()
}
pub(super) fn acts() -> Div {
    div().flex().justify_end().gap_2()
}

/// A line for a text and a button that holds a name, which comes below the text if need be.
pub(super) fn text_over_button(text: impl IntoElement) -> Div {
    let text = div()
        .debug_selector(|| "control-first-text".into())
        .child(text);
    row().flex_wrap().child(text.flex_1().min_w(px(160.)))
}
/// No wider than the line it is in: the name that it holds ends in an ellipsis.
pub(super) fn within_its_line<E: Styled>(holds_a_name: E) -> E {
    holds_a_name.flex_shrink_1().min_w_0().max_w_full()
}

/// A button of one device's. Two buttons with one id take each other's clicks.
pub(super) fn device_button(name: &str, device: &str) -> Button {
    let id = format!("{name}-{device}");
    button(SharedString::from(id.clone())).debug_selector(move || id)
}
pub(super) fn named_button(name: &'static str) -> Button {
    button(name).debug_selector(move || name.into())
}

impl Settings {
    /// Whether the paired devices' table has the Face ID column.
    pub(in crate::settings) fn has_control_column(&self) -> bool {
        let access = self.control.access.as_ref();
        access.is_some_and(|access| words::has_column(access, self.mac()))
    }

    /// A device's cell in the paired devices' Face ID column.
    pub(in crate::settings) fn control_cell(
        &self,
        device: &PairedDevice,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = format!("control-cell-{}", device.id);
        let column = div()
            .debug_selector(move || name)
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.))
            .text_size(px(font::CAPTION));
        let Some(cell) = self.cell_of(&device.id, cx) else {
            return column;
        };
        let tone = match cell.tone {
            Tone::Good => p.green,
            Tone::Warning => p.yellow,
            Tone::Quiet => p.subtle,
        };
        let state = div()
            .flex()
            .items_center()
            .gap_1()
            .text_color(tone)
            .children(cell.icon.map(|name| icon(name).size(px(14.)).flex_none()))
            .child(cell.text);
        let named = self.control.named(&device.id);
        let lines = cell.lines.into_iter().map(|line| match line {
            Line::Text(text) => div().text_color(p.subtle).child(text),
            Line::Bold(text) => div().font_weight(FontWeight::SEMIBOLD).child(text),
            Line::Acts(acts) => {
                let links = acts.into_iter().map(|act| self.act_link(act, &named, cx));
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_2()
                    .ml(px(-6.))
                    .children(links)
            }
        });
        let lines: Vec<_> = lines.collect();
        column.child(state).children(lines)
    }

    pub(super) fn cell_of(&self, id: &str, cx: &App) -> Option<Cell> {
        let access = self.control.access.as_ref()?;
        let device = self.control.device(id);
        let around = Around {
            access,
            mac: self.mac(),
            exempt_unsaved: self.control.exempt_unsaved.contains(id),
            code_unseen: CodesUnseen::of(id, cx) && !self.control.holds_code(),
            left: device.and_then(|device| self.control.left(device)),
        };
        Some(words::cell(device, &around))
    }

    fn act_link(&self, act: Act, device: &Named, cx: &mut Context<Self>) -> Button {
        let named = device.clone();
        device_button(act.name(), &device.id)
            .ghost()
            .xsmall()
            .label(act.label())
            .disabled(self.control.busy || self.control.opening.is_some())
            .on_click(cx.listener(move |view, _, _, cx| view.act(act, named.clone(), cx)))
    }

    pub(super) fn act(&mut self, act: Act, device: Named, cx: &mut Context<Self>) {
        match act {
            Act::SetUp | Act::SetUpAgain => self.open_control_code(device.id, cx),
            Act::MakeCode => self.make_control_code(device, cx),
            Act::MakeNewCode => {
                self.control.show(Sheet::NewCode(device));
                cx.notify();
            }
            Act::Exempt => self.ask_first(Take::Exempt, device, cx),
            Act::ExemptAgain => self.exempt_control(device, cx),
            Act::Require => self.require_again(device, cx),
            Act::Forget => self.ask_first(Take::Forget, device, cx),
        }
    }
}
