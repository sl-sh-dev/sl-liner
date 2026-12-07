use std::{borrow::Cow, io};
use unicode_width::UnicodeWidthStr;

/// Display width of the last line of a prompt (escape sequences do not count).
pub fn last_prompt_line_width<S: AsRef<str>>(s: S) -> usize {
    let last_prompt_line = handle_prompt(s.as_ref());
    text_width(&remove_codes(last_prompt_line))
}

/// Clean up pasted text: carriage returns (and CRLF) become newlines, other
/// control chars except tab are removed as are trailing newlines (pasting a
/// copied line does not leave an empty line after it).
pub fn clean_paste(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut text: String = text
        .chars()
        .filter(|&c| !c.is_control() || c == '\n' || c == '\t')
        .collect();
    text.truncate(text.trim_end_matches('\n').len());
    text
}

/// Display width of text, control characters (that do not move the cursor
/// right, \r, readline style \x01/\x02 markers...) have no width except tab
/// which is displayed as TAB_WIDTH spaces.
pub fn text_width(text: &str) -> usize {
    let tabs = text.matches('\t').count();
    text.split(char::is_control)
        .map(|s| s.width())
        .sum::<usize>()
        + tabs * TAB_WIDTH
}

/// Number of spaces a tab in the buffer is displayed as.
pub const TAB_WIDTH: usize = 4;

pub fn find_longest_common_prefix<T: Clone + Eq>(among: &[Vec<T>]) -> Option<Vec<T>> {
    let (first, rest) = among.split_first()?;
    let mut len = first.len();
    for s in rest {
        len = len.min(first.iter().zip(s).take_while(|(a, b)| a == b).count());
    }
    if len == 0 {
        None
    } else {
        Some(first[..len].to_vec())
    }
}

enum AnsiState {
    Norm,
    Esc,
    EscIntermediate,
    Csi,
    Osc,
    OscEsc,
}

/// Remove ANSI escape sequences (CSI and OSC as well as two byte escapes) from
/// input.
pub fn remove_codes(input: &str) -> Cow<'_, str> {
    if input.contains('\x1B') {
        let mut clean = String::new();

        let mut s = AnsiState::Norm;
        for c in input.chars() {
            match s {
                AnsiState::Norm => match c {
                    '\x1B' => s = AnsiState::Esc,
                    _ => clean.push(c),
                },
                AnsiState::Esc => match c {
                    '[' => s = AnsiState::Csi,
                    ']' => s = AnsiState::Osc,
                    // ESC ( B (from tput sgr0) and the like.
                    '\x20'..='\x2F' => s = AnsiState::EscIntermediate,
                    _ => s = AnsiState::Norm,
                },
                AnsiState::EscIntermediate if ('\x20'..='\x2F').contains(&c) => {}
                AnsiState::EscIntermediate => s = AnsiState::Norm,
                // A CSI sequence ends with a byte in 0x40..=0x7E.
                AnsiState::Csi if ('\x40'..='\x7E').contains(&c) => s = AnsiState::Norm,
                AnsiState::Csi => {}
                // An OSC sequence ends with BEL or ST (ESC \).
                AnsiState::Osc if c == '\x07' => s = AnsiState::Norm,
                AnsiState::Osc if c == '\x1B' => s = AnsiState::OscEsc,
                AnsiState::Osc => {}
                AnsiState::OscEsc if c == '\\' => s = AnsiState::Norm,
                AnsiState::OscEsc => s = AnsiState::Osc,
            }
        }

        Cow::Owned(clean)
    } else {
        Cow::Borrowed(input)
    }
}

/// Returns the last prompt line.
pub fn handle_prompt(full_prompt: &str) -> &str {
    if let Some(index) = full_prompt.rfind('\n') {
        let (_, prompt) = full_prompt.split_at(index + 1);
        prompt
    } else {
        full_prompt
    }
}

#[cfg(test)]
thread_local! {
    /// Terminal size in unit tests (80x24 if None).
    pub static TEST_TERMINAL_SIZE: std::cell::Cell<Option<(usize, usize)>> =
        const { std::cell::Cell::new(None) };
}

/// Terminal (columns, rows), 80x24 if it reports 0 (and in unit tests unless
/// set with TEST_TERMINAL_SIZE).
pub fn terminal_size() -> io::Result<(usize, usize)> {
    if cfg!(test) {
        #[cfg(test)]
        if let Some(size) = TEST_TERMINAL_SIZE.with(|s| s.get()) {
            return Ok(size);
        }
        Ok((80, 24))
    } else {
        let (cols, rows) = sl_console::terminal_size()?;
        let cols = if cols == 0 { 80 } else { cols as usize };
        let rows = if rows == 0 { 24 } else { rows as usize };
        Ok((cols, rows))
    }
}

pub fn terminal_width() -> io::Result<usize> {
    terminal_size().map(|(cols, _)| cols)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_remove_codes() {
        assert_eq!("plain", remove_codes("plain"));
        assert_eq!("red", remove_codes("\x1B[31mred\x1B[0m"));
        // CSI sequences can end with non alphabetic bytes.
        assert_eq!("ab", remove_codes("a\x1B[2~b"));
        assert_eq!("ab", remove_codes("a\x1B[1@b"));
        // OSC terminated with BEL or ST.
        assert_eq!("title", remove_codes("\x1B]0;window\x07title"));
        assert_eq!("title", remove_codes("\x1B]0;window\x1B\\title"));
        // Two byte escape.
        assert_eq!("ab", remove_codes("a\x1B=b"));
    }

    #[test]
    fn test_last_prompt_line_width() {
        assert_eq!(2, last_prompt_line_width("$ "));
        assert_eq!(2, last_prompt_line_width("first line\n$ "));
        assert_eq!(2, last_prompt_line_width("\x1B[32m$\x1B[0m "));
        // Wide chars take two columns.
        assert_eq!(3, last_prompt_line_width("\u{1f980} "));
        assert_eq!(2, last_prompt_line_width("\u{3bb} "));
        assert_eq!(0, last_prompt_line_width(""));
    }

    #[test]
    fn test_longest_common_prefix() {
        let v = |s: &str| s.chars().collect::<Vec<char>>();
        assert_eq!(None, find_longest_common_prefix::<char>(&[]));
        assert_eq!(Some(v("abc")), find_longest_common_prefix(&[v("abc")]));
        assert_eq!(
            Some(v("ab")),
            find_longest_common_prefix(&[v("abc"), v("abd"), v("ab")])
        );
        assert_eq!(None, find_longest_common_prefix(&[v("abc"), v("xbc")]));
        assert_eq!(None, find_longest_common_prefix(&[v("abc"), v("")]));
    }

    #[test]
    fn test_text_width_and_escapes() {
        assert_eq!(remove_codes("\x1b(B\x1b[m$ "), "$ ");
        assert_eq!(remove_codes("\x1b(Bx"), "x");
        assert_eq!(text_width("a\x01b\rc"), 3);
        assert_eq!(text_width("\u{4e2d}a"), 3);
        assert_eq!(last_prompt_line_width("\x01\x1b[1m\x02> "), 2);
    }

    #[test]
    fn test_clean_paste() {
        assert_eq!(clean_paste("a\r\nb\rc\n"), "a\nb\nc");
        assert_eq!(clean_paste("\ta\x1b[1mb\x00\u{9b}"), "\ta[1mb");
        assert_eq!(clean_paste("\n\r\n"), "");
        assert_eq!(text_width("\ta"), TAB_WIDTH + 1);
    }
}
