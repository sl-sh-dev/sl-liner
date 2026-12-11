//! Provides [DefaultEditorRules] for editor behaviors with custom override function.
//! See [NewlineRule] and [WordDivideRule], the traits that compose editor behaviors.
use crate::Buffer;

/// When the client inputs the newline character, '\n', the Editor can decide to *not* evalute the
/// newline if the provided implementation of this trait returns false. Default prevents evaluate
/// if the last non whitespace character is a backslash.
pub trait NewlineRule {
    fn evaluate_on_newline(&self, buf: &Buffer) -> bool {
        last_non_ws_char_was_not_backslash(buf)
    }
}

/// Default NewlineRule implementation.  Spaces and tabs after the backslash
/// are ignored (not newlines, an empty line after a continued line ends the
/// input).
pub fn last_non_ws_char_was_not_backslash(buf: &Buffer) -> bool {
    let mut found_backslash = false;
    for x in buf.range_graphemes_all().rev() {
        if x == " " || x == "\t" {
            continue;
        } else if x == "\\" {
            found_backslash = true;
            break;
        } else {
            break;
        }
    }
    // if the last non-whitespace character was not a backslash then we can evaluate the line, as
    // backslash is the user's way of indicating intent to insert a new line
    !found_backslash
}

/// When the Editor is trying to place the term cursor it needs to know how to divide the words to
/// determine its [`CursorPosition`](crate::CursorPosition) state.
pub trait WordDivideRule {
    fn divide_words(&self, buf: &Buffer) -> Vec<(usize, usize)> {
        divide_words_by_space(buf)
    }
}

/// Default WordDivideRule implementation: words are separated by whitespace
/// (spaces, tabs, newlines), a space escaped with a backslash is part of a
/// word.  On Windows a backslash is a path separator (not an escape) and
/// spaces and tabs in quotes (`"` or `'`) are part of a word (`"Some Dir\`,
/// as the filename completer inserts it), a quote ends at the end of the
/// line.
pub fn divide_words_by_space(buf: &Buffer) -> Vec<(usize, usize)> {
    divide_words(buf, cfg!(windows))
}

/// Split buf into words on whitespace, windows selects Windows conventions
/// (see [`divide_words_by_space`]).
pub(crate) fn divide_words(buf: &Buffer, windows: bool) -> Vec<(usize, usize)> {
    let mut res = Vec::new();

    let mut word_start = None;
    let mut escaped = false;
    let mut quote: Option<&str> = None;

    for (i, g) in buf.range_graphemes_all().enumerate() {
        let is_space = !g.is_empty() && g.chars().all(char::is_whitespace);
        let is_newline = is_space && g != " " && g != "\t";
        let separator = is_space && !(escaped && g == " ") && (quote.is_none() || is_newline);
        if separator {
            if let Some(start) = word_start.take() {
                res.push((start, i));
            }
        } else if word_start.is_none() {
            word_start = Some(i);
        }
        if windows {
            match quote {
                None if g == "\"" || g == "'" => quote = Some(g),
                Some(q) if g == q => quote = None,
                // A quote does not continue on the next line.
                Some(_) if is_newline => quote = None,
                _ => {}
            }
        } else {
            // A backslash escapes the next grapheme (\\ is an escaped
            // backslash).
            escaped = g == "\\" && !escaped;
        }
    }

    if let Some(start) = word_start {
        res.push((start, buf.num_graphemes()));
    }

    res
}

/// Trait that implements all editor rule behaviors, a mechanism to allow modification of the
/// library's behavior at runtime.
pub trait EditorRules
where
    Self: WordDivideRule + NewlineRule,
{
}

/// Provides default editor behavior and provides custom override function.
pub struct DefaultEditorRules<T, U>
where
    T: WordDivideRule,
    U: NewlineRule,
{
    word_divider_rule: T,
    newline_rule: U,
}

impl Default for DefaultEditorRules<DefaultWordDivideRule, DefaultNewlineRule> {
    fn default() -> Self {
        Self::new()
    }
}

impl DefaultEditorRules<DefaultWordDivideRule, DefaultNewlineRule> {
    pub fn new() -> Self {
        DefaultEditorRules {
            word_divider_rule: DefaultWordDivideRule {},
            newline_rule: DefaultNewlineRule {},
        }
    }
}

impl<T, U> EditorRules for DefaultEditorRules<T, U>
where
    T: WordDivideRule,
    U: NewlineRule,
{
}

impl<T, U> DefaultEditorRules<T, U>
where
    T: WordDivideRule,
    U: NewlineRule,
{
    pub fn custom(t: T, u: U) -> Self {
        DefaultEditorRules {
            word_divider_rule: t,
            newline_rule: u,
        }
    }
}

/// Struct with default newline behavior
pub struct DefaultNewlineRule;
impl NewlineRule for DefaultNewlineRule {}

/// Struct with default word divide behavior
pub struct DefaultWordDivideRule;
impl WordDivideRule for DefaultWordDivideRule {}

impl<T, U> NewlineRule for DefaultEditorRules<T, U>
where
    T: WordDivideRule,
    U: NewlineRule,
{
    fn evaluate_on_newline(&self, buf: &Buffer) -> bool {
        self.newline_rule.evaluate_on_newline(buf)
    }
}

impl<T, U> WordDivideRule for DefaultEditorRules<T, U>
where
    T: WordDivideRule,
    U: NewlineRule,
{
    fn divide_words(&self, buf: &Buffer) -> Vec<(usize, usize)> {
        self.word_divider_rule.divide_words(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str, windows: bool) -> Vec<String> {
        let buf = Buffer::from(s);
        divide_words(&buf, windows)
            .into_iter()
            .map(|(a, b)| buf.range(a, b).to_string())
            .collect()
    }

    #[test]
    fn unix_words() {
        assert_eq!(words(" ls  -l\ta\nb ", false), ["ls", "-l", "a", "b"]);
        assert_eq!(words("cd my\\ dir x", false), ["cd", "my\\ dir", "x"]);
        // only a space is escaped (\ then a newline continues the line)
        assert_eq!(words("ls \\\nb", false), ["ls", "\\", "b"]);
        assert_eq!(words("a\\\\ b", false), ["a\\\\", "b"]);
        // quotes do not group
        assert_eq!(words("echo \"a b", false), ["echo", "\"a", "b"]);
    }

    #[test]
    fn windows_words() {
        // A directory completion ends with \, a space after it ends the word.
        assert_eq!(words("cd subdir\\ ", true), ["cd", "subdir\\"]);
        assert_eq!(words("cd \"Some Dir\\", true), ["cd", "\"Some Dir\\"]);
        assert_eq!(
            words("copy \"a b\\c d\" e", true),
            ["copy", "\"a b\\c d\"", "e"]
        );
        // An unclosed quote ends at the end of the line.
        assert_eq!(words("\"a b\nc d", true), ["\"a b", "c", "d"]);
        // A tab in quotes, single quotes, the other quote in quotes.
        assert_eq!(
            words("cmd \"a\tb\" \"c d\" e", true),
            ["cmd", "\"a\tb\"", "\"c d\"", "e"]
        );
        assert_eq!(words("cd 'Some Dir\\", true), ["cd", "'Some Dir\\"]);
        assert_eq!(words("\"it's x\" y", true), ["\"it's x\"", "y"]);
    }
}
