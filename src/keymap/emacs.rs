use sl_console::event::{Key, KeyCode, KeyMod};
use std::io;
use unicode_segmentation::UnicodeSegmentation;

use crate::Completer;
use crate::Editor;
use crate::KeyMap;
use crate::buffer::Buffer;
use crate::cursor::CursorPosition;

/// Emacs keybindings for `Editor`. This is the default for `Context::read_line()`.
///
/// ```
/// use sl_liner::*;
/// use sl_liner::keymap;
///
/// struct EmptyCompleter;
/// impl Completer for EmptyCompleter {
///     fn completions(&mut self, _start: &str) -> Vec<Candidate> {
///         Vec::new()
///     }
/// }
///
/// let mut context = Context::new();
/// // This will hang github actions on windows...
/// //let res = context.read_line(Prompt::from("[prompt]$ "), None);
/// ```
#[derive(Default, Clone)]
pub struct Emacs {
    /// History index, the text inserted by the last Alt-. and the cursor
    /// after inserting it.
    last_arg_fetch: Option<(usize, String, usize)>,
}

impl Emacs {
    pub fn new() -> Self {
        Self::default()
    }

    fn handle_ctrl_key<'a>(&mut self, c: char, ed: &mut Editor<'a>) -> io::Result<()> {
        match c {
            'l' => ed.clear(),
            'a' => ed.move_cursor_to_start_of_line(),
            'e' => ed.move_cursor_to_end_of_line(),
            'b' => ed.move_cursor_left(1),
            'f' => ed.move_cursor_right(1),
            'd' => ed.delete_after_cursor(),
            'p' => ed.move_up(),
            'n' => ed.move_down(),
            'u' => ed.backward_kill_line(),
            'k' => ed.kill_line(),
            'w' => ed.delete_word_before_cursor(true),
            'x' => {
                if ed.undo().is_some() {
                    ed.move_cursor_to_end_of_buffer()
                } else {
                    ed.display_term()
                }
            }
            _ => Ok(()),
        }
    }

    fn handle_alt_key<'a>(&mut self, c: char, ed: &mut Editor<'a>) -> io::Result<()> {
        match c {
            '<' => ed.move_to_start_of_history(),
            '>' => ed.move_to_end_of_history(),
            'f' => emacs_move_word(ed, EmacsMoveDir::Right),
            'b' => emacs_move_word(ed, EmacsMoveDir::Left),
            'r' => {
                ed.revert()?;
                Ok(())
            }
            '.' => self.handle_last_arg_fetch(ed),
            _ => Ok(()),
        }
    }

    fn handle_last_arg_fetch<'a>(&mut self, ed: &mut Editor<'a>) -> io::Result<()> {
        // Empty history means no last arg to fetch.
        if ed.history().is_empty() {
            return Ok(());
        }

        let history_index = match &self.last_arg_fetch {
            Some((0, _, _)) => return Ok(()),
            Some((x, _, _)) => *x - 1,
            None => ed
                .current_history_location()
                .unwrap_or(ed.history().len() - 1),
        };
        if history_index >= ed.history().len() {
            return Ok(());
        }

        // If did a last arg fetch just before this, we need to delete it so it can be replaced by
        // this last arg fetch.
        // Only if it is still right before the cursor (keys handled outside the
        // keymap, Tab completion for instance, do not reset it).
        if let Some((_, inserted, end)) = &self.last_arg_fetch {
            let num = inserted.as_str().graphemes(true).count();
            let start = end.saturating_sub(num);
            if ed.cursor() == *end && ed.current_buffer().range(start, *end) == inserted {
                ed.delete_until(start)?;
            }
        }

        // Actually insert it
        let buf: Buffer = ed.history()[history_index].into();
        let before = ed.current_buffer().num_graphemes();
        if let Some(last_arg) = buf.last_arg() {
            ed.insert_str_after_cursor(last_arg)?;
        }
        let inserted = ed.current_buffer().num_graphemes() - before;
        let end = ed.cursor();
        let text = ed
            .current_buffer()
            .range(end.saturating_sub(inserted), end)
            .to_string();

        // Edit the index in case the user does a last arg fetch again.
        self.last_arg_fetch = Some((history_index, text, end));

        Ok(())
    }
}

impl KeyMap for Emacs {
    fn init<'a>(&mut self, _ed: &mut Editor<'a>) {
        self.last_arg_fetch = None;
    }

    fn handle_paste<'a>(
        &mut self,
        text: &str,
        ed: &mut Editor<'a>,
        _handler: &mut dyn Completer,
    ) -> io::Result<()> {
        // Like a typed key a paste ends an Alt-. sequence.
        self.last_arg_fetch = None;
        ed.skip_completions_hint();
        ed.insert_pasted(text)?;
        ed.flush()
    }

    fn handle_key_core<'a>(&mut self, key: Key, ed: &mut Editor<'a>) -> io::Result<()> {
        match (key.code, key.mods) {
            (KeyCode::Char('.'), Some(KeyMod::Alt)) => {}
            _ => self.last_arg_fetch = None,
        }
        // Up and Down keep the column (across shorter lines), any other key
        // starts from the cursor's
        if !matches!(
            (key.code, key.mods),
            (KeyCode::Up | KeyCode::Down, None) | (KeyCode::Char('p' | 'n'), Some(KeyMod::Ctrl))
        ) {
            ed.forget_column();
        }

        match (key.code, key.mods) {
            // Alt-Backspace (Alt-Ctrl-H on terminals where Backspace sends ^H).
            (KeyCode::Backspace, Some(KeyMod::Alt))
            | (KeyCode::Char('h'), Some(KeyMod::AltCtrl)) => ed.delete_word_before_cursor(true),
            (KeyCode::Char(c), key_mod) => match key_mod {
                None => ed.insert_after_cursor(c),
                Some(KeyMod::Alt) => self.handle_alt_key(c, ed),
                Some(KeyMod::Ctrl) => self.handle_ctrl_key(c, ed),
                _ => Ok(()),
            },
            (key_code, None) => match key_code {
                KeyCode::Left => ed.move_cursor_left(1),
                KeyCode::Right => ed.move_cursor_right(1),
                KeyCode::Up => ed.move_up(),
                KeyCode::Down => ed.move_down(),
                KeyCode::Home => ed.move_cursor_to_start_of_line(),
                KeyCode::End => ed.move_cursor_to_end_of_line(),
                KeyCode::Backspace => ed.delete_before_cursor(),
                KeyCode::Delete => ed.delete_after_cursor(),
                KeyCode::Null => Ok(()),
                _ => Ok(()),
            },
            _ => Ok(()),
        }
    }
}

#[derive(PartialEq, Clone, Copy)]
enum EmacsMoveDir {
    Left,
    Right,
}

fn emacs_move_word(ed: &mut Editor, direction: EmacsMoveDir) -> io::Result<()> {
    let (words, pos) = ed.get_words_and_cursor_position();

    let word_index = match pos {
        CursorPosition::InWord(i) => Some(i),
        CursorPosition::OnWordLeftEdge(mut i) => {
            if i > 0 && direction == EmacsMoveDir::Left {
                i -= 1;
            }
            Some(i)
        }
        CursorPosition::OnWordRightEdge(mut i) => {
            if i + 1 < words.len() && direction == EmacsMoveDir::Right {
                i += 1;
            }
            Some(i)
        }
        CursorPosition::InSpace(left, right) => match direction {
            EmacsMoveDir::Left => left,
            EmacsMoveDir::Right => right,
        },
    };

    match word_index {
        None => Ok(()),
        Some(i) => {
            let (start, end) = words[i];

            let new_cursor_pos = match direction {
                EmacsMoveDir::Left => start,
                EmacsMoveDir::Right => end,
            };

            ed.move_cursor_to(new_cursor_pos)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BasicCompleter, Candidate, Completer, DefaultEditorRules, Editor, History, KeyMap,
        MenuStyle, Prompt,
    };
    use sl_console::event::Key;

    fn simulate_key_codes<'a, 'b, M: KeyMap, I>(
        keymap: &mut M,
        ed: &mut Editor<'a>,
        keys: I,
    ) -> bool
    where
        I: IntoIterator<Item = &'b KeyCode>,
    {
        for k in keys {
            if keymap
                .handle_key(
                    Key {
                        code: *k,
                        mods: None,
                    },
                    ed,
                    &mut EmptyCompleter,
                )
                .unwrap()
            {
                return true;
            }
        }

        false
    }

    fn simulate_keys<'a, 'b, M: KeyMap, I>(keymap: &mut M, ed: &mut Editor<'a>, keys: I) -> bool
    where
        I: IntoIterator<Item = &'b Key>,
    {
        for k in keys {
            if keymap.handle_key(*k, ed, &mut EmptyCompleter).unwrap() {
                return true;
            }
        }

        false
    }

    /// Drive keys through a keymap with a real completer (the helpers above use
    /// an empty completer, so they cannot exercise completion).
    fn send_keys<'a, M: KeyMap, I>(
        keymap: &mut M,
        ed: &mut Editor<'a>,
        completer: &mut dyn Completer,
        keys: I,
    ) -> bool
    where
        I: IntoIterator<Item = KeyCode>,
    {
        for code in keys {
            if keymap
                .handle_key(Key { code, mods: None }, ed, completer)
                .unwrap()
            {
                return true;
            }
        }
        false
    }

    struct EmptyCompleter;

    impl Completer for EmptyCompleter {
        fn completions(&mut self, _start: &str) -> Vec<Candidate> {
            Vec::default()
        }
    }

    #[test]
    fn enter_is_done() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        ed.insert_str_after_cursor("done").unwrap();
        assert_eq!(ed.cursor(), 4);

        assert!(simulate_key_codes(
            &mut map,
            &mut ed,
            [KeyCode::Char('\n')].iter()
        ));

        assert_eq!(ed.cursor(), 4);
        assert_eq!(String::from(ed), "done");
    }

    #[test]
    fn completion_menu_keys_emacs() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("$ "),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        let mut completer = BasicCompleter::new(vec!["apple", "apricot", "avocado"]);
        ed.insert_str_after_cursor("a").unwrap();

        // Tab opens the menu (the common prefix is just "a", so it opens).
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('\t')]);
        assert!(ed.completion_menu_open());

        // Down moves the highlight to the second candidate; Enter accepts it
        // without finishing the line (a second Enter runs it).
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Down]);
        let done = send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('\n')]);
        assert!(!done);
        assert!(!ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "apricot");
    }

    #[test]
    fn completion_menu_close_emacs() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("$ "),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        let mut completer = BasicCompleter::new(vec!["apple", "apricot", "avocado"]);
        ed.insert_str_after_cursor("a").unwrap();

        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('\t')]);
        assert!(ed.completion_menu_open());
        // Esc closes the menu without changing the line.
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Esc]);
        assert!(!ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "a");
    }

    #[test]
    fn menu_complete_nav_keys_close_menu_without_corrupting() {
        // In MenuComplete the InlineList navigation keys (Down/Up/Right) are not
        // menu keys: they keep their usual binding and close the menu, instead
        // of moving a highlight the cycle does not use (which would desync the
        // tracked index from the buffer and insert the wrong candidate).
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("$ "),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        ed.set_menu_style(MenuStyle::MenuComplete);
        let mut map = Emacs::new();
        let mut completer = BasicCompleter::new(vec!["apple", "apricot", "avocado"]);
        ed.insert_str_after_cursor("a").unwrap();

        // The menu opens (the common prefix "a" does not extend the word).
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('\t')]);
        assert!(ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "a");

        // Down closes the menu and leaves the line intact.
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Down]);
        assert!(!ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "a");

        // Right too (reopen the menu first).
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('\t')]);
        assert!(ed.completion_menu_open());
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Right]);
        assert!(!ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "a");
    }

    #[test]
    fn typing_filters_the_open_menu() {
        // With the InlineList menu open, typing narrows the list (the menu stays
        // open) instead of closing it.
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("$ "),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        let mut completer = BasicCompleter::new(vec!["apple", "avocado", "banana"]);
        ed.insert_str_after_cursor("a").unwrap();
        // The menu opens on "a" ([apple, avocado]).
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('\t')]);
        assert!(ed.completion_menu_open());
        // Typing "v" filters to [avocado]; the menu stays open.
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('v')]);
        assert!(ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "av");
        // Enter accepts the filtered candidate (a second Enter would run it).
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('\n')]);
        assert_eq!(ed.current_buffer().to_string(), "avocado");
        assert!(!ed.completion_menu_open());
    }

    #[test]
    fn backspace_unfilters_the_open_menu() {
        // Backspacing while the menu is open widens the list back out.
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("$ "),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        let mut completer = BasicCompleter::new(vec!["apple", "avocado", "banana"]);
        ed.insert_str_after_cursor("a").unwrap();
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('\t')]); // [apple, avocado]
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('v')]); // -> [avocado]
        assert_eq!(ed.current_buffer().to_string(), "av");
        // Backspace widens back to [apple, avocado]; the menu stays open.
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Backspace]);
        assert!(ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "a");
        // Accepting takes the first of the widened list ("apple").
        send_keys(&mut map, &mut ed, &mut completer, [KeyCode::Char('\n')]);
        assert_eq!(ed.current_buffer().to_string(), "apple");
    }

    #[test]
    fn move_cursor_left() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        ed.insert_str_after_cursor("let").unwrap();
        assert_eq!(ed.cursor(), 3);

        simulate_key_codes(
            &mut map,
            &mut ed,
            [KeyCode::Left, KeyCode::Char('f')].iter(),
        );

        assert_eq!(ed.cursor(), 3);
        assert_eq!(String::from(ed), "left");
    }

    #[test]
    fn move_word() {
        let mut out = Vec::new();

        let mut history = History::new();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        ed.insert_str_after_cursor("abc def ghi").unwrap();
        assert_eq!(ed.cursor(), 11);

        simulate_keys(
            &mut map,
            &mut ed,
            [Key::new_mod(KeyCode::Char('b'), KeyMod::Alt)].iter(),
        );

        // Move to `g`
        assert_eq!(ed.cursor(), 8);

        simulate_keys(
            &mut map,
            &mut ed,
            [
                Key::new_mod(KeyCode::Char('b'), KeyMod::Alt),
                Key::new_mod(KeyCode::Char('f'), KeyMod::Alt),
            ]
            .iter(),
        );

        // Move to the char after `f`
        assert_eq!(ed.cursor(), 7);
    }

    #[test]
    fn cursor_movement() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        ed.insert_str_after_cursor("right").unwrap();
        assert_eq!(ed.cursor(), 5);

        simulate_key_codes(
            &mut map,
            &mut ed,
            [KeyCode::Left, KeyCode::Left, KeyCode::Right].iter(),
        );

        assert_eq!(ed.cursor(), 4);
    }

    #[test]
    /// ctrl-h should act as backspace
    fn ctrl_h() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        ed.insert_str_after_cursor("not empty").unwrap();

        let res = map.handle_key(
            Key::new_mod(KeyCode::Char('h'), KeyMod::Ctrl),
            &mut ed,
            &mut EmptyCompleter,
        );
        assert!(res.is_ok());
        assert_eq!(ed.current_buffer().to_string(), "not empt".to_string());
    }

    fn alt(c: char) -> Key {
        Key::new_mod(KeyCode::Char(c), KeyMod::Alt)
    }

    #[test]
    fn alt_backspace_deletes_word() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        ed.insert_str_after_cursor("one two three").unwrap();
        // sl-console reports Alt-Backspace as Backspace with Alt.
        simulate_keys(
            &mut map,
            &mut ed,
            [Key::new_mod(KeyCode::Backspace, KeyMod::Alt)].iter(),
        );
        assert_eq!(ed.current_buffer().to_string(), "one two ");
        simulate_keys(
            &mut map,
            &mut ed,
            [Key::new_mod(KeyCode::Char('w'), KeyMod::Ctrl)].iter(),
        );
        assert_eq!(ed.current_buffer().to_string(), "one ");
    }

    #[test]
    fn last_arg_fetch() {
        let mut out = Vec::new();
        let mut history = History::new();
        history.push("ls \u{65e5}\u{672c}\u{8a9e}").unwrap();
        history.push("echo short").unwrap();
        history.push("cat /etc/hosts").unwrap();
        history.push("cat longer_argument").unwrap();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        ed.insert_str_after_cursor("vi ").unwrap();
        simulate_keys(&mut map, &mut ed, [alt('.')].iter());
        assert_eq!(ed.current_buffer().to_string(), "vi longer_argument");
        // The whole argument, not the last unicode word.
        simulate_keys(&mut map, &mut ed, [alt('.')].iter());
        assert_eq!(ed.current_buffer().to_string(), "vi /etc/hosts");
        simulate_keys(&mut map, &mut ed, [alt('.')].iter());
        assert_eq!(ed.current_buffer().to_string(), "vi short");
        // Wide chars, the previous arg used to be deleted by display width.
        simulate_keys(&mut map, &mut ed, [alt('.')].iter());
        assert_eq!(
            ed.current_buffer().to_string(),
            "vi \u{65e5}\u{672c}\u{8a9e}"
        );
        simulate_keys(&mut map, &mut ed, [alt('.')].iter());
        assert_eq!(
            ed.current_buffer().to_string(),
            "vi \u{65e5}\u{672c}\u{8a9e}"
        );
        // Another key ends the fetch.
        simulate_keys(
            &mut map,
            &mut ed,
            [Key::new(KeyCode::Char(' ')), alt('.')].iter(),
        );
        assert_eq!(
            ed.current_buffer().to_string(),
            "vi \u{65e5}\u{672c}\u{8a9e} longer_argument"
        );
    }

    #[test]
    fn emacs_editing_keys() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        let ctrl = |c| Key::new_mod(KeyCode::Char(c), KeyMod::Ctrl);
        ed.insert_str_after_cursor("hello world").unwrap();
        simulate_keys(&mut map, &mut ed, [ctrl('a'), ctrl('d')].iter());
        assert_eq!(ed.current_buffer().to_string(), "ello world");
        simulate_keys(&mut map, &mut ed, [ctrl('f'), ctrl('f'), ctrl('k')].iter());
        assert_eq!(ed.current_buffer().to_string(), "el");
        simulate_keys(&mut map, &mut ed, [ctrl('x')].iter());
        assert_eq!(ed.current_buffer().to_string(), "ello world");
        simulate_keys(&mut map, &mut ed, [ctrl('e'), ctrl('b'), ctrl('u')].iter());
        assert_eq!(ed.current_buffer().to_string(), "d");
        simulate_keys(&mut map, &mut ed, [alt('r')].iter());
        assert_eq!(ed.current_buffer().to_string(), "");
        // Ctrl-D with text is delete, not EOF.
        simulate_keys(
            &mut map,
            &mut ed,
            [
                Key::new(KeyCode::Char('x')),
                Key::new(KeyCode::Home),
                ctrl('d'),
            ]
            .iter(),
        );
        assert_eq!(ed.current_buffer().to_string(), "");
    }

    #[test]
    fn ctrl_c_ends_line() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        {
            let mut ed = Editor::new(
                &mut out,
                Prompt::from("$ "),
                None,
                &mut history,
                &mut buf,
                &rules,
            )
            .unwrap();
            let mut map = Emacs::new();
            // Line ending in a backslash, Ctrl-C used to add a newline to it
            // (and not end the line on the terminal).
            ed.insert_str_after_cursor("abc \\").unwrap();
            let res = map.handle_key(
                Key::new_mod(KeyCode::Char('c'), KeyMod::Ctrl),
                &mut ed,
                &mut EmptyCompleter,
            );
            assert_eq!(res.unwrap_err().kind(), io::ErrorKind::Interrupted);
            assert_eq!(ed.current_buffer().to_string(), "abc \\");
        }
        let s = String::from_utf8(out).unwrap();
        assert!(
            s.ends_with("$ abc \\\r\x1B[7C\x1B[39m\x1B[49m\r\n"),
            "{:?}",
            s
        );
    }

    #[test]
    fn last_arg_fetch_after_other_edit() {
        // Text added outside of the keymap (Tab completion) after an Alt-.
        // means the next Alt-. does not delete the previous argument.
        let mut out = Vec::new();
        let mut history = History::new();
        history.push("echo one").unwrap();
        history.push("cat foo").unwrap();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        ed.insert_str_after_cursor("vi ").unwrap();
        simulate_keys(&mut map, &mut ed, [alt('.')].iter());
        assert_eq!(ed.current_buffer().to_string(), "vi foo");
        ed.insert_str_after_cursor("bar.rs ").unwrap();
        simulate_keys(&mut map, &mut ed, [alt('.')].iter());
        assert_eq!(ed.current_buffer().to_string(), "vi foobar.rs one");
    }

    #[test]
    fn alt_ctrl_h_deletes_word() {
        // Alt-Backspace on terminals where Backspace sends ^H.
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::with_capacity(512);
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = Emacs::new();
        ed.insert_str_after_cursor("one two").unwrap();
        simulate_keys(
            &mut map,
            &mut ed,
            [Key::new_mod(KeyCode::Char('h'), KeyMod::AltCtrl)].iter(),
        );
        assert_eq!(ed.current_buffer().to_string(), "one ");
    }
}
