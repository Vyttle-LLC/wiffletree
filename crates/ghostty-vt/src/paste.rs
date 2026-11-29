use crate::{Error, Terminal, check, ffi};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pasted {
    /// Bytes to write to the shell.
    Bytes(Vec<u8>),
    /// The text could run a command as it is pasted. Ask the human, then call
    /// [`Terminal::paste_anyway`].
    NeedsConfirmation,
}

impl Terminal {
    /// Pasted text as the program expects it. Text of more than one line runs as it is pasted
    /// unless the program brackets pastes, so that asks first.
    pub fn paste(&mut self, text: &str) -> Result<Pasted, Error> {
        let has_line_end = text.contains(['\n', '\r']);
        if has_line_end && !self.brackets_paste()? {
            return Ok(Pasted::NeedsConfirmation);
        }
        self.paste_anyway(text).map(Pasted::Bytes)
    }

    /// Pasted text with every control character that could end a bracketed paste, or act as a
    /// key, replaced by a space.
    pub fn paste_anyway(&mut self, text: &str) -> Result<Vec<u8>, Error> {
        if text.is_empty() {
            return Ok(Vec::new());
        }
        let bracketed = self.brackets_paste()?;
        let mut text = without_controls(text).into_bytes();
        let mut bytes = vec![0; text.len() + 32];
        let mut length = 0;
        // SAFETY: both buffers are valid for their lengths; the first is edited in place, within
        // its length, and is not read as UTF-8 afterwards.
        check(unsafe {
            ffi::ghostty_paste_encode(
                text.as_mut_ptr().cast(),
                text.len(),
                bracketed,
                bytes.as_mut_ptr(),
                bytes.len(),
                &mut length,
            )
        })?;
        bytes.truncate(length);
        Ok(bytes)
    }
}

/// The engine replaces ESC and others but not the C1 controls, and U+009B starts an escape
/// sequence in programs that decode them.
fn without_controls(text: &str) -> String {
    let keep = |c: char| !c.is_control() || matches!(c, '\n' | '\r' | '\t');
    text.chars()
        .map(|c| if keep(c) { c } else { ' ' })
        .collect()
}
