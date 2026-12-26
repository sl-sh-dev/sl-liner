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

/// Where the editing loop gets its input: the console (or a script in
/// tests).
trait EventSource {
    /// The next event and the raw bytes it was parsed from, an error of kind
    /// WouldBlock if nothing came within timeout (None waits forever), None
    /// at the end of input.
    fn next_event(
        &mut self,
        timeout: Option<time::Duration>,
    ) -> Option<io::Result<(Event, Vec<u8>)>>;

    /// Is more input waiting now?
    fn input_waiting(&mut self) -> bool;
}

impl EventSource for console::Conin {
    fn next_event(
        &mut self,
        timeout: Option<time::Duration>,
    ) -> Option<io::Result<(Event, Vec<u8>)>> {
        self.get_event_and_raw(timeout)
    }

    fn input_waiting(&mut self) -> bool {
        self.poll(Some(time::Duration::ZERO))
    }
}

/// How long typing must pause before the color closure is run.
const COLOR_DELAY: time::Duration = time::Duration::from_millis(200);

/// Edit a line with keys (and pastes) from input until it is done (Ok), at
/// the end of input (an UnexpectedEof error) or on an error (Ctrl-C and
/// Ctrl-D on an empty line are errors from the keymap).
fn edit_loop(
    ed: &mut Editor<'_>,
    keymap: &mut dyn KeyMap,
    handler: &mut dyn Completer,
    paste: &mut PasteState,
    input: &mut dyn EventSource,
) -> io::Result<()> {
    keymap.init(ed);
    ed.use_closure(false);
    let mut do_color = false;
    loop {
        let timeout = if paste.in_paste {
            Some(PASTE_TIMEOUT)
        } else if do_color {
            Some(COLOR_DELAY)
        } else {
            None
        };
        match input.next_event(timeout) {
            Some(Ok((event, raw))) => match paste.on_event(&event, &raw) {
                PasteAction::NotPaste => {
                    if let Event::Key(key) = event {
                        do_color = true;
                        // More input already waiting (when it can not be told
                        // from pasted text), keymaps use this to not treat it
                        // as commands.
                        ed.set_input_pending(paste.input_pending(|| input.input_waiting()));
                        if keymap.handle_key(key, ed, handler)? {
                            return Ok(());
                        }
                    }
                }
                PasteAction::Consumed => {}
                PasteAction::Done(text) => {
                    do_color = true;
                    keymap.handle_paste(&text, ed, handler)?;
                }
            },
            Some(Err(err)) if err.kind() == io::ErrorKind::WouldBlock => {
                if let Some(text) = paste.timeout() {
                    do_color = true;
                    keymap.handle_paste(&text, ed, handler)?;
                } else if do_color {
                    ed.use_closure(true);
                    ed.display_term()?;
                    ed.use_closure(false);
                    do_color = false;
                }
            }
            Some(Err(err)) => return Err(err),
            // The console has no more input (EOF).
            None => {
                // Probably can not write either, report the EOF.
                let _ = ed.finish_line();
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "end of input"));
            }
        }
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
    /// use sl_liner::{Candidate, Completer, Context, Prompt};
    ///
    /// struct EmptyCompleter;
    ///
    /// impl Completer for EmptyCompleter {
    ///     fn completions(&mut self, _start: &str) -> Vec<Candidate> {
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
        edit_loop(
            &mut ed,
            &mut *self.keymap,
            &mut *self.handler,
            &mut self.paste,
            &mut conin,
        )?;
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

    /// A scripted input for edit_loop.
    enum In {
        Ev(Event, Vec<u8>),
        /// Nothing within the timeout.
        Timeout,
        Fail,
    }

    #[derive(Default)]
    struct Script {
        items: std::collections::VecDeque<In>,
        /// The timeout of each read.
        timeouts: Vec<Option<time::Duration>>,
    }

    impl EventSource for Script {
        fn next_event(
            &mut self,
            timeout: Option<time::Duration>,
        ) -> Option<io::Result<(Event, Vec<u8>)>> {
            self.timeouts.push(timeout);
            match self.items.pop_front()? {
                In::Ev(event, raw) => Some(Ok((event, raw))),
                In::Timeout => {
                    assert!(timeout.is_some(), "a timeout while waiting forever");
                    Some(Err(io::ErrorKind::WouldBlock.into()))
                }
                In::Fail => Some(Err(io::Error::other("read failed"))),
            }
        }

        fn input_waiting(&mut self) -> bool {
            matches!(self.items.front(), Some(In::Ev(..)))
        }
    }

    impl Script {
        fn typed(mut self, s: &str) -> Self {
            for c in s.chars() {
                let key = if c == '\x1B' {
                    Key::new(KeyCode::Esc)
                } else {
                    Key::new(KeyCode::Char(c))
                };
                let raw = if c == '\n' {
                    "\r".into()
                } else {
                    c.to_string()
                };
                self.items
                    .push_back(In::Ev(Event::Key(key), raw.into_bytes()));
            }
            self
        }

        fn key(mut self, key: Key) -> Self {
            self.items.push_back(In::Ev(Event::Key(key), vec![]));
            self
        }

        fn paste_start(mut self) -> Self {
            self.items
                .push_back(In::Ev(Event::PasteStart, b"\x1B[200~".to_vec()));
            self
        }

        fn paste_end(mut self) -> Self {
            self.items
                .push_back(In::Ev(Event::PasteEnd, b"\x1B[201~".to_vec()));
            self
        }

        fn pasted(self, s: &str) -> Self {
            self.paste_start().typed(s).paste_end()
        }

        fn then(mut self, item: In) -> Self {
            self.items.push_back(item);
            self
        }
    }

    use sl_console::event::{Key, KeyCode, KeyMod};

    /// Run edit_loop on the script, the result, the line and the script (with
    /// what is left of it).
    fn run(
        keymap: &mut dyn KeyMap,
        paste: &mut PasteState,
        mut script: Script,
        closure: Option<ColorClosure>,
    ) -> (io::Result<()>, String, Script) {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("$ "),
            closure,
            &mut history,
            &mut buf,
            &rules,
        )
        .unwrap();
        let res = edit_loop(&mut ed, keymap, &mut EmptyCompleter, paste, &mut script);
        (res, String::from(ed), script)
    }

    fn emacs(script: Script) -> (io::Result<()>, String, Script) {
        run(
            &mut keymap::Emacs::new(),
            &mut PasteState::default(),
            script,
            None,
        )
    }

    #[test]
    fn loop_typed_line() {
        let (res, line, script) = emacs(Script::default().typed("ab\n").typed("more"));
        res.unwrap();
        assert_eq!(line, "ab");
        // Enter ends the loop, the rest is not read.
        assert_eq!(script.items.len(), 4);
        // Ignores other events.
        let (res, line, _) = emacs(
            Script::default()
                .typed("a")
                .then(In::Ev(Event::Unsupported(b"\x1B[?1;2c".to_vec()), vec![]))
                .typed("b\n"),
        );
        res.unwrap();
        assert_eq!(line, "ab");
    }

    #[test]
    fn loop_paste_is_text() {
        // The pasted newline and tab are text.
        let (res, line, _) = emacs(Script::default().typed("x").pasted("a\n\tb\n").typed("\n"));
        res.unwrap();
        assert_eq!(line, "xa\n\tb");
    }

    #[test]
    fn loop_paste_timeout() {
        // The end of the paste is lost: after PASTE_TIMEOUT it is inserted.
        let (res, line, script) = emacs(
            Script::default()
                .paste_start()
                .typed("ab")
                .then(In::Timeout)
                .typed("\n"),
        );
        res.unwrap();
        assert_eq!(line, "ab");
        assert_eq!(script.timeouts[1], Some(PASTE_TIMEOUT));
        // The Enter after it ends the line (it is not pasted).
        assert_eq!(script.timeouts.len(), 5);
    }

    #[test]
    fn loop_eof_and_errors() {
        let (res, line, _) = emacs(Script::default().typed("ab"));
        assert_eq!(res.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(line, "ab");
        let (res, _, _) = emacs(Script::default().typed("ab").then(In::Fail));
        assert_eq!(res.unwrap_err().to_string(), "read failed");
        let (res, _, _) = emacs(
            Script::default()
                .typed("ab")
                .key(Key::new_mod(KeyCode::Char('c'), KeyMod::Ctrl)),
        );
        assert_eq!(res.unwrap_err().kind(), io::ErrorKind::Interrupted);
        let (res, _, _) =
            emacs(Script::default().key(Key::new_mod(KeyCode::Char('d'), KeyMod::Ctrl)));
        assert_eq!(res.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn loop_color_after_pause() {
        use std::cell::Cell;
        use std::rc::Rc;
        let calls = Rc::new(Cell::new(0));
        let calls2 = calls.clone();
        let closure: ColorClosure = Box::new(move |s: &str| {
            calls2.set(calls2.get() + 1);
            s.to_string()
        });
        let (res, line, script) = run(
            &mut keymap::Emacs::new(),
            &mut PasteState::default(),
            Script::default().typed("ab").then(In::Timeout).typed("c\n"),
            Some(closure),
        );
        res.unwrap();
        assert_eq!(line, "abc");
        // Not while typing, once after the pause (and when the line is
        // done).
        assert_eq!(calls.get(), 2);
        // Waits for the first key, then for a pause, after the colors are
        // done waits again.
        assert_eq!(
            script.timeouts,
            [
                None,
                Some(COLOR_DELAY),
                Some(COLOR_DELAY),
                None,
                Some(COLOR_DELAY)
            ]
        );
    }

    #[test]
    fn loop_vi_esc_sequence_and_paste() {
        let vi = || {
            let mut vi = keymap::Vi::new();
            vi.set_esc_sequence('j', 'k', 1000);
            vi
        };
        // A pasted jk is text.
        let mut paste = PasteState::default();
        let (res, line, _) = run(
            &mut vi(),
            &mut paste,
            Script::default().pasted("jk").typed("x\n"),
            None,
        );
        res.unwrap();
        assert_eq!(line, "jkx");
        // The terminal supports bracketed paste (it sent one), typed jk
        // arriving together (a slow link) is the esc sequence.
        let (res, line, _) = run(
            &mut vi(),
            &mut paste,
            Script::default().typed("ajkx\n"),
            None,
        );
        res.unwrap();
        assert_eq!(line, "");
        // No bracketed paste seen: keys arriving together may be a paste,
        // jk is text.
        let (res, line, _) = run(
            &mut vi(),
            &mut PasteState::default(),
            Script::default().typed("ajkx\n"),
            None,
        );
        res.unwrap();
        assert_eq!(line, "ajkx");
    }
}
