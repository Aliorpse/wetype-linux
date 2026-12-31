//! Full-width Chinese punctuation mapping with paired quotes and decimal awareness.

/// Stateful Chinese punctuation mapper.
#[derive(Debug, Default)]
pub struct PunctuationState {
    double_quote_open: bool,
    single_quote_open: bool,
    last_was_digit: bool,
}

impl PunctuationState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that an ASCII digit was just typed so a following `.` remains a
    /// half-width decimal point (e.g. `3.14`).
    pub fn note_digit(&mut self) {
        self.last_was_digit = true;
    }

    /// Clear the "previous key was digit" flag (on reset or non-digit output).
    pub fn clear_digit(&mut self) {
        self.last_was_digit = false;
    }

    /// Reset all punctuation state (paired quotes and digit tracking) on focus change.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Map an ASCII punctuation character to its Chinese full-width counterpart,
    /// updating paired-quote state as needed.
    ///
    /// Returns `None` if `ch` should be passed through unchanged.
    pub fn map(&mut self, ch: char) -> Option<&'static str> {
        let was_digit = self.last_was_digit;
        self.last_was_digit = false;

        match ch {
            ',' => Some("，"),
            '.' => {
                if was_digit {
                    None
                } else {
                    Some("。")
                }
            }
            '?' => Some("？"),
            '!' => Some("！"),
            ':' => Some("："),
            ';' => Some("；"),
            '(' => Some("（"),
            ')' => Some("）"),
            '[' => Some("【"),
            ']' => Some("】"),
            '<' => Some("《"),
            '>' => Some("》"),
            '\\' => Some("、"),
            '^' => Some("……"),
            '_' => Some("——"),
            '`' => Some("·"),
            '$' => Some("￥"),
            '"' => {
                self.double_quote_open = !self.double_quote_open;
                Some(if self.double_quote_open { "“" } else { "”" })
            }
            '\'' => {
                self.single_quote_open = !self.single_quote_open;
                Some(if self.single_quote_open { "‘" } else { "’" })
            }
            _ => None,
        }
    }
}
