//! Making strings a program chose safe to show or open.

const LONGEST_TITLE: usize = 200;
pub(crate) const LONGEST_LINK: usize = 2048;

/// A title without characters that hide, reorder or break text.
pub(crate) fn title(text: &str) -> String {
    let visible = text.chars().filter(|c| !is_deceptive(*c));
    let title: String = visible.take(LONGEST_TITLE).collect();
    title.trim().to_owned()
}

/// The link, when it is `http` or `https` with a host, names no user, which would make
/// `https://bank.example@evil.example` look like the bank, and has no character that could
/// deceive. Links found in plain output go through this too.
pub fn web_link(link: &str) -> Option<String> {
    let (scheme, rest) = link.split_once("://")?;
    if !["http", "https"]
        .iter()
        .any(|s| s.eq_ignore_ascii_case(scheme))
    {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.split(':').next()?;
    let safe = link.len() <= LONGEST_LINK
        && !host.is_empty()
        && !authority.contains('@')
        // Some readers take a backslash for a slash, so they disagree on where the host ends.
        && !link.chars().any(|c| c == '\\' || c.is_whitespace() || is_deceptive(c));
    safe.then(|| link.to_owned())
}

/// Control characters, and the format characters that reorder or hide the text around them.
fn is_deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
            | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_web_links_pass() {
        for good in [
            "https://example.com",
            "HTTP://example.com:8080/a?b=c@d#e",
            "https://[::1]:3000/",
            "https://exämple.com/ü",
        ] {
            assert_eq!(web_link(good).as_deref(), Some(good));
        }
        for bad in [
            "file:///System/Applications/Calculator.app",
            "javascript://example.com/%0aalert(1)",
            "ssh://example.com",
            "example.com",
            "https://",
            "https:///path",
            "https://:80/",
            "https://bank.example@evil.example/",
            "https://bank.example\\@evil.example/",
            "https://bank.example\\.evil.example/",
            "https://example.com/a b",
            "https://example.com/\u{202e}gpj.exe",
            " https://example.com",
            "https://example.com/\n",
        ] {
            assert_eq!(web_link(bad), None, "{bad:?}");
        }
        assert_eq!(
            web_link(&format!("https://example.com/{}", "a".repeat(2048))),
            None
        );
    }

    #[test]
    fn titles_lose_controls_and_deceptive_characters_and_length() {
        assert_eq!(title(" vim\u{202e} a\u{9b}\n\u{200b}b\t"), "vim ab");
        assert_eq!(title(&"é".repeat(500)).chars().count(), LONGEST_TITLE);
        assert_eq!(title("日本 👩"), "日本 👩");
    }
}
