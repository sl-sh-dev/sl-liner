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

/// Tracks bracketed paste to tell pasted text from typed keys.
#[derive(Debug, Default, Clone, Copy)]
struct PasteState {
    /// Between a paste start and end.
    in_paste: bool,
    /// The terminal reported a paste, it supports bracketed paste.
    supported: bool,
}

impl PasteState {
    /// Update for a paste event, returns false if it was not one.
    fn on_event(&mut self, event: &Event) -> bool {
        match event {
            Event::PasteStart => {
                self.in_paste = true;
                self.supported = true;
                true
            }
            Event::PasteEnd => {
                self.in_paste = false;
                true
            }
            _ => false,
        }
    }

    /// Is the key just read part of pasted text (or followed by more input
    /// that is already waiting)?  Without bracketed paste (or before the
    /// terminal has shown it supports it) input already waiting is taken as
    /// pasted, otherwise only text between paste start and end is pasted so
    /// typed keys that arrive together (a slow link) are still typed.
    fn input_pending(&self, poll: impl FnOnce() -> bool) -> bool {
        self.in_paste || (!self.supported && poll())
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
        // A paste does not continue into the next line.
        self.paste.in_paste = false;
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
            let c = if do_color {
                conin.get_event_timeout(timeout)
            } else {
                conin.get_event()
            };
            match c {
                Some(Ok(Event::Key(key))) => {
                    do_color = true;
                    // Pasted text (or more input already waiting), keymaps
                    // use this to not treat it as commands.
                    ed.set_input_pending(
                        self.paste
                            .input_pending(|| conin.poll(Some(time::Duration::ZERO))),
                    );
                    if self.keymap.handle_key(key, &mut ed, &mut *self.handler)? {
                        break;
                    }
                }
                Some(Ok(event)) => {
                    self.paste.on_event(&event);
                }
                Some(Err(err)) if err.kind() == io::ErrorKind::WouldBlock => {
                    if do_color {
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
        let mut p = PasteState::default();
        // No bracketed paste seen yet, input waiting means pasted.
        assert!(p.input_pending(|| true));
        assert!(!p.input_pending(|| false));
        assert!(!p.on_event(&Event::Unsupported(vec![1])));
        assert!(p.on_event(&Event::PasteStart));
        assert!(p.input_pending(|| false));
        assert!(p.on_event(&Event::PasteEnd));
        // The terminal supports bracketed paste, typed keys that arrive
        // together are not pasted.
        assert!(!p.input_pending(|| true));
        assert!(!p.input_pending(|| panic!("no need to poll")));
    }

    #[test]
    fn bracketed_paste_guard() {
        let mut out = Vec::new();
        let guard = BracketedPasteGuard::new(&mut out).unwrap();
        assert_eq!(out, b"\x1B[?2004h");
        // Drop writes to the console (if there is one), must not panic.
        drop(guard);
    }
}
