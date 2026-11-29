//! A device's name as the app shows it. The device chose it, so it may be anything: these
//! screens ask the human to decide by it, and it must not change what is around it.
mod marks;

use crate::palette::Palette;
use crate::ui::font;
use gpui::{Div, InteractiveElement as _, ParentElement as _, Styled as _, div, px};
use marks::is_mark;

/// A device as a screen names it: two may have one name, so the start of its id is beside it.
/// Nothing is decided by either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShownName {
    pub(crate) name: String,
    /// The first 8 characters of its id.
    pub(crate) id: String,
}
impl ShownName {
    pub(crate) fn of(name: &str, device_id: &str) -> Self {
        let hex = device_id.chars().filter(char::is_ascii_hexdigit);
        Self {
            name: plain_name(name),
            id: hex.take(8).collect(),
        }
    }
    /// "Michael's iPhone (e4519b07)", where only text can go.
    pub(crate) fn text(&self) -> String {
        match self.id.as_str() {
            "" => self.name.clone(),
            id => format!("{} ({id})", self.name),
        }
    }
    /// The name, cut short where it must be, and the id, which never is.
    pub(crate) fn label(&self, p: Palette) -> Div {
        div()
            .flex()
            .items_baseline()
            .gap(px(6.))
            .min_w_0()
            .child(div().min_w_0().truncate().child(self.name.clone()))
            .child(self.id_label(p))
    }
    pub(crate) fn id_label(&self, p: Palette) -> Div {
        div()
            .debug_selector(|| "device-id".into())
            .flex_none()
            .text_size(px(font::CAPTION))
            .text_color(p.subtle)
            .child(self.id.clone())
    }
}

const LONGEST: usize = 40;
/// Marks in a row on one letter, as ordinary Burmese words have, and too few to draw far over
/// other lines.
const MOST_MARKS: usize = 4;

/// `name` as one short line of visible text, in its own direction.
pub(crate) fn plain_name(name: &str) -> String {
    let mut plain = String::new();
    let (mut length, mut marks) = (0, 0);
    for c in name.chars() {
        let c = if c.is_whitespace() { ' ' } else { c };
        if is_hidden(c) || (c == ' ' && (plain.is_empty() || plain.ends_with(' '))) {
            continue;
        }
        marks = if is_mark(c) { marks + 1 } else { 0 };
        if marks > MOST_MARKS || (marks > 0 && plain.is_empty()) {
            continue;
        }
        if length == LONGEST {
            plain.truncate(plain.trim_end().len());
            plain.push('…');
            break;
        }
        plain.push(c);
        length += 1;
    }
    plain.truncate(plain.trim_end().len());
    if plain.is_empty() {
        return "A device with no name".into();
    }
    match plain.chars().any(is_right_to_left) {
        // Isolated, so it does not reorder the sentence it is put in.
        true => format!("\u{2068}{plain}\u{2069}"),
        false => plain,
    }
}

/// Controls, direction marks, and what draws as nothing or as blank space.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffd}' | '\u{e000}'..='\u{f8ff}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{10ffff}')
}

fn is_right_to_left(c: char) -> bool {
    matches!(c,
        '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'
        | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}

#[cfg(test)]
mod tests {
    use super::{LONGEST, ShownName, plain_name};

    #[test]
    fn the_start_of_the_id_comes_last_whatever_the_name_says() {
        let id = "e4519b07".repeat(8);
        assert_eq!(ShownName::of("iPhone", &id).text(), "iPhone (e4519b07)");
        let hostile = [
            ("iPad (b07d22e4)\n\u{202e}", "iPad (b07d22e4) (e4519b07)"),
            ("", "A device with no name (e4519b07)"),
        ];
        for (name, shown) in hostile {
            assert_eq!(ShownName::of(name, &id).text(), shown);
        }
        let long = ShownName::of(&"W".repeat(5000), &id).text();
        assert!(long.ends_with("… (e4519b07)"), "{long}");
        assert_eq!(ShownName::of("iPhone", "\u{202e}x\ne4").id, "e4");
        assert_eq!(ShownName::of("iPhone", "xyz").text(), "iPhone");
    }

    #[test]
    fn no_mark_of_any_script_piles_up_on_a_letter() {
        let some = [
            '\u{670}',
            '\u{483}',
            '\u{93f}',
            '\u{302a}',
            '\u{20dd}',
            '\u{1e944}',
        ];
        let named = ('\u{6d6}'..='\u{6dc}').chain('\u{730}'..='\u{74a}');
        for mark in named.chain(some) {
            let shown = plain_name(&format!("a{}b", mark.to_string().repeat(40)));
            let kept = shown.chars().filter(|c| *c == mark).count();
            assert_eq!(kept, 4, "U+{:04X}", u32::from(mark));
        }
        // Forty different ones are forty in a row all the same.
        let forty: String = ('\u{300}'..='\u{327}').collect();
        let shown = plain_name(&format!("a{forty}b"));
        assert_eq!(shown, "a\u{300}\u{301}\u{302}\u{303}b");
    }

    #[test]
    fn a_name_in_a_script_that_stacks_marks_keeps_its_letters() {
        // "Town" in Burmese, a word with four marks on one letter, and names in Thai and Hindi.
        let town = "\u{1019}\u{103c}\u{102d}\u{102f}\u{1037}";
        for name in [town, "ไอโฟนของที่รัก", "क्षितिज"] {
            assert_eq!(plain_name(name), name);
        }
    }

    #[test]
    fn an_ordinary_name_is_shown_as_it_is() {
        for name in [
            "Michael’s iPhone",
            "Zoë’s <b>iPad</b> **2**",
            "京子の電話",
            "📱 %@ \\n",
        ] {
            assert_eq!(plain_name(name), name);
        }
    }

    #[test]
    fn a_hostile_name_is_one_short_visible_line() {
        assert_eq!(
            plain_name("iPhone\nAllow\tnow\u{2028}x"),
            "iPhone Allow now x"
        );
        assert_eq!(
            plain_name("\u{202e}enohPi\u{2066}\u{200b}\0\x1b[31m"),
            "enohPi[31m"
        );
        assert_eq!(plain_name("  iPhone   4  "), "iPhone 4");
        for blank in ["", " \n", "\u{200b}\u{3164}", "\u{301}\u{302}"] {
            assert_eq!(plain_name(blank), "A device with no name");
        }
        let long = plain_name(&"x".repeat(5000));
        assert_eq!(long.chars().count(), LONGEST + 1);
        assert!(long.ends_with('…'));
        let stacked = format!("a{}b", "\u{301}".repeat(400));
        assert_eq!(plain_name(&stacked), "a\u{301}\u{301}\u{301}\u{301}b");
    }

    #[test]
    fn a_right_to_left_name_is_kept_apart_from_its_sentence() {
        assert_eq!(plain_name("אייפון 4"), "\u{2068}אייפון 4\u{2069}");
    }
}
