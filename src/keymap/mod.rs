//! Interface for Vi and Emacs KeyMaps
use crate::editor::Enter;
use crate::{Completer, Editor, Event, EventKind, MenuStyle};
use sl_console::event::{Key, KeyCode, KeyMod};
use std::io::{self, ErrorKind};

/// A set of key bindings.
///
/// [`KeyMap::handle_key`] handles the bindings shared by all keymaps (Enter,
/// Tab completion, Ctrl-C, Ctrl-D, history search with Ctrl-R/Ctrl-S,
/// accepting autosuggestions) and passes other keys to
/// [`KeyMap::handle_key_core`].
pub trait KeyMap {
    /// Handle a key that is not one of the shared bindings.
    fn handle_key_core<'a>(&mut self, key: Key, editor: &mut Editor<'a>) -> io::Result<()>;

    /// Called before editing a new line.
    fn init<'a>(&mut self, _editor: &mut Editor<'a>) {}

    /// Return true to have key go to [`KeyMap::handle_key_core`] instead of
    /// the shared bindings (except for Ctrl-C and Ctrl-D, which always work).
    /// For instance Vi uses Ctrl-R for redo in normal mode.
    fn overrides_key(&self, _key: Key, _editor: &Editor<'_>) -> bool {
        false
    }

    /// Called when Enter (or Alt-Enter) is pressed, before the line is
    /// evaluated or a newline inserted.  For instance Vi starts a new insert
    /// (undo and repeat) after a cursor movement.
    fn before_newline<'a>(&mut self, _editor: &mut Editor<'a>) {}

    /// Called after Enter inserted a newline (the line continues).  For
    /// instance Vi records it as part of an insert to repeat.
    fn after_newline<'a>(&mut self, _editor: &mut Editor<'a>) {}

    /// Insert pasted text (bracketed paste), it is text and not keys (a
    /// pasted newline does not end the line).  The default closes the
    /// completion list and inserts the text, Vi also records it as part of an
    /// insert to repeat.
    fn handle_paste<'a>(
        &mut self,
        text: &str,
        editor: &mut Editor<'a>,
        _handler: &mut dyn Completer,
    ) -> io::Result<()> {
        editor.skip_completions_hint();
        editor.insert_pasted(text)?;
        editor.flush()
    }

    fn handle_key<'a>(
        &mut self,
        mut key: Key,
        editor: &mut Editor<'a>,
        handler: &mut dyn Completer,
    ) -> io::Result<bool> {
        let mut done = false;

        handler.on_event(Event::new(editor, EventKind::BeforeKey(key)));

        let is_empty = editor.current_buffer().is_empty();

        if key.code == KeyCode::Char('h') && key.mods == Some(KeyMod::Ctrl) {
            // XXX: Might need to change this when remappable keybindings are added.
            key = Key::new(KeyCode::Backspace);
        }

        match (key.code, key.mods) {
            // Errors finishing the display are ignored so the caller sees the
            // interrupt/EOF.
            (KeyCode::Char('c'), Some(KeyMod::Ctrl)) => {
                let _ = editor.finish_line();
                return Err(io::Error::new(ErrorKind::Interrupted, "ctrl-c"));
            }
            // if the current buffer is empty, treat ctrl-d as eof
            (KeyCode::Char('d'), Some(KeyMod::Ctrl)) if is_empty => {
                let _ = editor.finish_line();
                return Err(io::Error::new(ErrorKind::UnexpectedEof, "ctrl-d"));
            }
            // A completion menu is open: these keys drive the menu instead of
            // their usual binding (and do not end the line).  Tab opens/moves
            // and Enter accepts are handled by the shared bindings below.
            // Moving/accepting only makes sense for the InlineList menu; in
            // MenuComplete these keys keep their usual binding (and close the
            // menu), so the cycle state (highlight index vs the buffer) is not
            // disturbed.
            (KeyCode::Down, None) | (KeyCode::Char('n'), Some(KeyMod::Ctrl))
                if editor.completion_menu_open()
                    && editor.menu_style() == MenuStyle::InlineList =>
            {
                editor.move_completion(1)?;
            }
            (KeyCode::Up, None) | (KeyCode::Char('p'), Some(KeyMod::Ctrl))
                if editor.completion_menu_open()
                    && editor.menu_style() == MenuStyle::InlineList =>
            {
                editor.move_completion(-1)?;
            }
            (KeyCode::Right, None)
                if editor.completion_menu_open()
                    && editor.menu_style() == MenuStyle::InlineList =>
            {
                editor.accept_completion()?;
            }
            (KeyCode::Esc, None) | (KeyCode::Char('g'), Some(KeyMod::Ctrl))
                if editor.completion_menu_open() =>
            {
                editor.close_completion()?;
            }
            _ if self.overrides_key(key, editor) => {
                self.handle_key_core(key, editor)?;
                editor.skip_completions_hint();
            }
            (KeyCode::Char('\t'), None) => editor.complete(handler)?,
            // Typing (or backspacing) while the InlineList menu is open refilters
            // the list to the word before the cursor instead of closing it: the
            // list narrows as you type and widens again on backspace.  Control
            // characters (Tab, Enter, ...) keep their own bindings.
            (KeyCode::Char(c), None | Some(KeyMod::Shift))
                if !c.is_control()
                    && editor.completion_menu_open()
                    && editor.menu_style() == MenuStyle::InlineList =>
            {
                // Insert the character and recompute the list, drawing once at
                // the end.  Holding the display suppresses the intermediate
                // redraw from the insert (the new character over the old list).
                // The release is captured (not `?`-propagated) and the work
                // error is reported first, so a failed step still redraws
                // instead of leaving the display held.
                editor.hold_display(true)?;
                let result = self
                    .handle_key_core(key, editor)
                    .and_then(|()| editor.refilter_completion(handler));
                let shown = editor.hold_display(false);
                result?;
                shown?;
            }
            (KeyCode::Backspace, None)
                if editor.completion_menu_open()
                    && editor.menu_style() == MenuStyle::InlineList =>
            {
                // Same single-redraw hold as the Char arm above.
                editor.hold_display(true)?;
                let result = self
                    .handle_key_core(key, editor)
                    .and_then(|()| editor.refilter_completion(handler));
                let shown = editor.hold_display(false);
                result?;
                shown?;
            }
            // Alt-Enter inserts a newline (at the cursor) without ending the
            // line.
            (KeyCode::Char('\n'), Some(KeyMod::Alt)) => {
                self.before_newline(editor);
                editor.insert_newline()?;
                self.after_newline(editor);
            }
            (KeyCode::Char('\n'), None) => {
                self.before_newline(editor);
                match editor.enter()? {
                    Enter::Done => done = true,
                    Enter::NewlineInserted => self.after_newline(editor),
                    Enter::Other => {}
                }
            }
            (KeyCode::Char('f'), Some(KeyMod::Ctrl))
                if editor.is_currently_showing_autosuggestion() =>
            {
                editor.accept_autosuggestion()?;
            }
            (KeyCode::Char('r'), Some(KeyMod::Ctrl)) => {
                editor.search(false)?;
            }
            (KeyCode::Char('s'), Some(KeyMod::Ctrl)) => {
                editor.search(true)?;
            }
            (KeyCode::Right, None)
                if editor.is_currently_showing_autosuggestion()
                    && editor.is_cursor_at_end_of_line() =>
            {
                editor.accept_autosuggestion()?;
            }
            _ => {
                self.handle_key_core(key, editor)?;
                editor.skip_completions_hint();
            }
        };

        handler.on_event(Event::new(editor, EventKind::AfterKey(key)));

        editor.flush()?;

        Ok(done)
    }
}

pub mod vi;
pub use vi::Vi;

pub mod emacs;
pub use emacs::Emacs;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Candidate, DefaultEditorRules, History, Prompt};
    use sl_console::event::Key;
    use std::io::ErrorKind;

    #[derive(Default)]
    struct TestKeyMap;

    impl KeyMap for TestKeyMap {
        fn handle_key_core<'a>(&mut self, _: Key, _: &mut Editor<'a>) -> io::Result<()> {
            Ok(())
        }
    }

    struct EmptyCompleter;

    impl Completer for EmptyCompleter {
        fn completions(&mut self, _start: &str) -> Vec<Candidate> {
            Vec::default()
        }
    }

    #[test]
    /// when the current buffer is empty, ctrl-d generates and eof error
    fn ctrl_d_empty() {
        let mut out = Vec::new();
        let mut history = History::new();
        let rules = DefaultEditorRules::default();
        let mut buf = String::with_capacity(512);
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = TestKeyMap;

        let res = map.handle_key(
            Key::new_mod(KeyCode::Char('d'), KeyMod::Ctrl),
            &mut ed,
            &mut EmptyCompleter,
        );
        assert!(res.is_err());
        assert_eq!(res.err().unwrap().kind(), ErrorKind::UnexpectedEof);
    }

    #[test]
    /// when the current buffer is not empty, ctrl-d should be ignored
    fn ctrl_d_non_empty() {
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
        let mut map = TestKeyMap;
        ed.insert_str_after_cursor("not empty").unwrap();

        let res = map.handle_key(
            Key::new_mod(KeyCode::Char('d'), KeyMod::Ctrl),
            &mut ed,
            &mut EmptyCompleter,
        );
        assert!(res.is_ok());
    }

    #[test]
    /// ctrl-c should generate an error
    fn ctrl_c() {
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
        let mut map = TestKeyMap;

        let res = map.handle_key(
            Key::new_mod(KeyCode::Char('c'), KeyMod::Ctrl),
            &mut ed,
            &mut EmptyCompleter,
        );
        assert!(res.is_err());
        assert_eq!(res.err().unwrap().kind(), ErrorKind::Interrupted);
    }

    struct TwoCompleter;

    impl Completer for TwoCompleter {
        fn completions(&mut self, _start: &str) -> Vec<Candidate> {
            vec!["foo".into(), "bar".into()]
        }
    }

    #[test]
    /// The default handle_paste (a keymap that does not override it) inserts
    /// the text cleaned up and closes the completion list.
    fn default_handle_paste() {
        let mut out = Vec::new();
        let mut history = History::new();
        let rules = DefaultEditorRules::default();
        let mut buf = String::with_capacity(512);
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let mut map = TestKeyMap;
        map.handle_key(Key::new(KeyCode::Char('\t')), &mut ed, &mut TwoCompleter)
            .unwrap();
        map.handle_paste("a\r\nb\x1B\n", &mut ed, &mut EmptyCompleter)
            .unwrap();
        assert_eq!(ed.current_buffer().to_string(), "a\nb");
        // Tab completes the pasted word (no list to cycle through).
        map.handle_key(Key::new(KeyCode::Char('\t')), &mut ed, &mut EmptyCompleter)
            .unwrap();
        assert_eq!(ed.current_buffer().to_string(), "a\nb");
    }
}
