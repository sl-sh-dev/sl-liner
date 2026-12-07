use std::io::{self, Write};
use std::time;

use sl_console::event::Event;
use sl_console::input::{DisableBracketedPaste, EnableBracketedPaste};
use sl_console::*;

use super::*;

pub type ColorClosure = Box<dyn FnMut(&str) -> String>;

/// Primary interface to readline-like functionality
pub struct Context {
    pub history: History,
    rules: Box<dyn EditorRules>,
    buf: String,
    handler: Box<dyn Completer>,
    keymap: Box<dyn KeyMap>,
    bracketed_paste: bool,
    paste: PasteState,
}

/// Longest gap in a paste before it is taken as ended (its end marker was
/// lost), so keys are not swallowed forever.
const PASTE_TIMEOUT: time::Duration = time::Duration::from_secs(2);

/// Bracketed paste: collects pasted text and tells it from typed keys.
#[derive(Debug, Default, Clone)]
struct PasteState {
    /// Between a paste start and end.
    in_paste: bool,
    /// The terminal reported a paste, it supports bracketed paste.
    supported: bool,
    /// The pasted bytes so far.
    bytes: Vec<u8>,
}

/// What to do with an event (see [`PasteState::on_event`]).
#[derive(Debug, PartialEq, Eq)]
enum PasteAction {
    /// Not part of a paste.
    NotPaste,
    /// Part of a paste, nothing to do yet.
    Consumed,
    /// The paste ended, insert this text.
    Done(String),
}

impl PasteState {
    /// Start of a line, a paste does not continue into it.
    fn reset_line(&mut self) {
        self.in_paste = false;
        self.bytes.clear();
    }

    /// Handle an event and the raw bytes it was parsed from.
    fn on_event(&mut self, event: &Event, raw: &[u8]) -> PasteAction {
        match event {
            // Pasted text that looks like a paste start (or a new paste
            // after a lost end) is kept.
            Event::PasteStart if self.in_paste => {
                self.bytes.extend_from_slice(raw);
                PasteAction::Consumed
            }
            Event::PasteStart => {
                self.in_paste = true;
                self.supported = true;
                self.bytes.clear();
                PasteAction::Consumed
            }
            Event::PasteEnd if self.in_paste => PasteAction::Done(self.end()),
            // The end of a paste that timed out.
            Event::PasteEnd => PasteAction::Consumed,
            // The text as sent, not the keys it looks like.
            _ if self.in_paste => {
                self.bytes.extend_from_slice(raw);
                PasteAction::Consumed
            }
            _ => PasteAction::NotPaste,
        }
    }

    /// No input for PASTE_TIMEOUT, ends a paste (returns its text).
    fn timeout(&mut self) -> Option<String> {
        self.in_paste.then(|| self.end())
    }

    fn end(&mut self) -> String {
        self.in_paste = false;
        let text = String::from_utf8_lossy(&self.bytes).into_owned();
        self.bytes.clear();
        text
    }

    /// Is more input already waiting after a typed key (pasted text or type
    /// ahead)?  Once the terminal has shown it supports bracketed paste
    /// (pasted text does not get here) this is always false, so typed keys
    /// that arrive together (a slow link) are still typed.
    fn input_pending(&self, poll: impl FnOnce() -> bool) -> bool {
        !self.supported && poll()
    }
}

/// Bracketed paste is on while this exists.
struct BracketedPasteGuard;

impl BracketedPasteGuard {
    fn new<W: Write>(out: &mut W) -> io::Result<Self> {
        out.write_all(EnableBracketedPaste.as_ref())?;
        Ok(BracketedPasteGuard)
    }
}

impl Drop for BracketedPasteGuard {
    fn drop(&mut self) {
        // Errors are ignored, nothing to do about them here.
        if let Ok(mut out) = console::conout_r() {
            let _ = out.write_all(DisableBracketedPaste.as_ref());
            let _ = out.flush();
        }
    }
}

impl Default for Context {
    fn default() -> Self {
        Self::new()
    }
}

impl Context {
    pub fn new() -> Self {
        Context {
            history: History::new(),
            rules: Box::new(DefaultEditorRules::default()),
            buf: String::with_capacity(512),
            handler: Box::new(EmptyCompleter::new()),
            keymap: Box::new(keymap::Emacs::new()),
            bracketed_paste: true,
            paste: PasteState::default(),
        }
    }

    /// Turn bracketed paste on or off (on by default).  With it the terminal
    /// marks pasted text, so it is not taken as commands (e.g. the vi esc
    /// sequence, see [`keymap::Vi::set_esc_sequence`]).  It is only on while
    /// a line is read.
    pub fn set_bracketed_paste(&mut self, on: bool) -> &mut Self {
        self.bracketed_paste = on;
        if !on {
            self.paste = PasteState::default();
        }
        self
    }

    pub fn set_completer(&mut self, completer: Box<dyn Completer>) -> &mut Self {
        self.handler = completer;
        self
    }

    pub fn set_keymap(&mut self, keymap: Box<dyn KeyMap>) -> &mut Self {
        self.keymap = keymap;
        self
    }

    pub fn set_editor_rules(&mut self, rules: Box<dyn EditorRules>) -> &mut Self {
        self.rules = rules;
        self
    }

    /// Creates an `Editor` and feeds it keypresses from stdin until the line is entered.
    /// The output is stdout.
    /// The returned line has the newline removed.
    /// Before returning, will revert all changes to the history buffers.
    pub fn read_line(&mut self, prompt: Prompt, f: Option<ColorClosure>) -> io::Result<String> {
        self.edit_line(prompt, f, Buffer::new())
    }

    /// Same as `Context.read_line()`, but passes the provided initial buffer to the editor.
    ///
    /// ```no_run
    /// use sl_liner::{Context, Completer, Prompt};
    ///
    /// struct EmptyCompleter;
    ///
    /// impl Completer for EmptyCompleter {
    ///     fn completions(&mut self, _start: &str) -> Vec<String> {
    ///         Vec::new()
    ///     }
    /// }
    ///
    /// let mut context = Context::new();
    /// context.set_completer(Box::new(EmptyCompleter{}));
    /// let line =
    ///     context.edit_line(Prompt::from("[prompt]$ "),
    ///                       Some(Box::new(|s| String::from(s))),
    ///                       "some initial buffer");
    /// ```
    pub fn edit_line<B: Into<Buffer>>(
        &mut self,
        prompt: Prompt,
        f: Option<ColorClosure>,
        buffer: B,
    ) -> io::Result<String> {
        con_init()?;
        let mut conout = conout().lock().into_raw_mode()?;
        let _paste_guard = if self.bracketed_paste {
            Some(BracketedPasteGuard::new(&mut conout)?)
        } else {
            None
        };
        self.paste.reset_line();
        let mut conin = conin();
        let mut ed = Editor::new_with_init_buffer(
            &mut conout,
            prompt,
            f,
            &mut self.history,
            &mut self.buf,
            buffer,
            &*self.rules,
        )?;
        self.keymap.init(&mut ed);
        ed.use_closure(false);
        let mut do_color = false;
        let timeout = time::Duration::from_millis(200);
        loop {
            let c = if self.paste.in_paste {
                conin.get_event_and_raw(Some(PASTE_TIMEOUT))
            } else if do_color {
                conin.get_event_and_raw(Some(timeout))
            } else {
                conin.get_event_and_raw(None)
            };
            match c {
                Some(Ok((event, raw))) => match self.paste.on_event(&event, &raw) {
                    PasteAction::NotPaste => {
                        if let Event::Key(key) = event {
                            do_color = true;
                            // More input already waiting (when it can not be
                            // told from pasted text), keymaps use this to not
                            // treat it as commands.
                            ed.set_input_pending(
                                self.paste
                                    .input_pending(|| conin.poll(Some(time::Duration::ZERO))),
                            );
                            if self.keymap.handle_key(key, &mut ed, &mut *self.handler)? {
                                break;
                            }
                        }
                    }
                    PasteAction::Consumed => {}
                    PasteAction::Done(text) => {
                        do_color = true;
                        self.keymap
                            .handle_paste(&text, &mut ed, &mut *self.handler)?;
                    }
                },
                Some(Err(err)) if err.kind() == io::ErrorKind::WouldBlock => {
                    if let Some(text) = self.paste.timeout() {
                        do_color = true;
                        self.keymap
                            .handle_paste(&text, &mut ed, &mut *self.handler)?;
                    } else if do_color {
                        ed.use_closure(true);
                        ed.display_term()?;
                        ed.use_closure(false);
                        do_color = false;
                    }
                }
                Some(Err(err)) => {
                    return Err(err);
                }
                // The console has no more input (EOF).
                None => {
                    // Probably can not write either, report the EOF.
                    let _ = ed.finish_line();
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "end of input"));
                }
            }
        }
        Ok(ed.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_state() {
        let key = |c| {
            Event::Key(sl_console::event::Key::new(
                sl_console::event::KeyCode::Char(c),
            ))
        };
        let mut p = PasteState::default();
        // No bracketed paste seen yet, input waiting means pasted.
        assert!(p.input_pending(|| true));
        assert!(!p.input_pending(|| false));
        assert_eq!(p.on_event(&key('a'), b"a"), PasteAction::NotPaste);
        assert_eq!(p.timeout(), None);
        // A paste collects the raw bytes (not the keys they parse to).
        assert_eq!(
            p.on_event(&Event::PasteStart, b"\x1B[200~"),
            PasteAction::Consumed
        );
        assert_eq!(p.on_event(&key('a'), b"a"), PasteAction::Consumed);
        assert_eq!(p.on_event(&key('\n'), b"\r"), PasteAction::Consumed);
        assert_eq!(
            p.on_event(&key('\u{e9}'), "\u{e9}".as_bytes()),
            PasteAction::Consumed
        );
        assert_eq!(
            p.on_event(&Event::PasteEnd, b"\x1B[201~"),
            PasteAction::Done("a\r\u{e9}".to_string())
        );
        assert_eq!(p.on_event(&key('b'), b"b"), PasteAction::NotPaste);
        // The terminal supports bracketed paste, typed keys that arrive
        // together are not pasted.
        assert!(!p.input_pending(|| true));
        assert!(!p.input_pending(|| panic!("no need to poll")));
        // A paste whose end was lost ends on a timeout, the late end is
        // ignored.
        p.on_event(&Event::PasteStart, b"");
        p.on_event(&key('x'), b"x");
        assert_eq!(p.timeout(), Some("x".to_string()));
        assert_eq!(p.on_event(&Event::PasteEnd, b""), PasteAction::Consumed);
        assert_eq!(p.on_event(&key('y'), b"y"), PasteAction::NotPaste);
        // A new line does not continue a paste.
        p.on_event(&Event::PasteStart, b"");
        p.on_event(&key('x'), b"x");
        p.reset_line();
        assert_eq!(p.on_event(&key('y'), b"y"), PasteAction::NotPaste);
    }

    #[test]
    fn bracketed_paste_guard() {
        let mut out = Vec::new();
        let guard = BracketedPasteGuard::new(&mut out).unwrap();
        assert_eq!(out, b"\x1B[?2004h");
        // Drop writes to the console (if there is one), must not panic.
        drop(guard);
    }

    #[test]
    fn paste_start_in_paste_keeps_text() {
        // Pasted text that looks like a paste start (or a new paste after a
        // lost end) does not drop the text before it.
        use sl_console::event::{Key, KeyCode};
        let key = |c| Event::Key(Key::new(KeyCode::Char(c)));
        let mut p = PasteState::default();
        p.on_event(&Event::PasteStart, b"\x1B[200~");
        p.on_event(&key('a'), b"a");
        p.on_event(&Event::PasteStart, b"\x1B[200~");
        p.on_event(&key('b'), b"b");
        assert_eq!(
            p.on_event(&Event::PasteEnd, b"\x1B[201~"),
            PasteAction::Done("a\x1B[200~b".to_string())
        );
    }
}
