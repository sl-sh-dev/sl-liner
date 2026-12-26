use std::io;

use sl_console::{self, color};

use crate::context::ColorClosure;
use crate::cursor::CursorPosition;
use crate::event::*;
use crate::prompt::Prompt;
use crate::{Buffer, Cursor};
use crate::{Candidate, Completer, EditorRules, MenuStyle, Terminal, util};
use crate::{History, Metrics};

/// Is g a newline (ends a line of a multi-line buffer)?
fn is_newline(g: Option<&str>) -> bool {
    matches!(g, Some("\n" | "\r\n"))
}

/// What the enter key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Enter {
    /// The line is done.
    Done,
    /// A newline was inserted (the line continues).
    NewlineInserted,
    /// Something else (closed the completion list).
    Other,
}

/// Where the editor is on the screen, see [`Editor::screen_layout`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ScreenLayout {
    /// The row of the terminal cursor, 0 is the first row the editor shows.
    pub cursor_row: usize,
    /// The column of the terminal cursor, 0 is the first.
    pub cursor_col: usize,
    /// The number of rows the editor shows (a completion list, the last line
    /// of the prompt and the buffer), 0 if it shows nothing.
    pub rows: usize,
}

/// The core line editor. Displays and provides editing for history and the new buffer.
pub struct Editor<'a> {
    prompt: Prompt,
    history: &'a mut History,
    editor_rules: &'a dyn EditorRules,

    // w/ buffer and pos/count directives maintain the location of the terminal's
    // cursor
    cursor: Cursor<'a>,

    // Buffer for the new line (ie. not from editing history)
    new_buf: Buffer,

    // Buffer to use when editing history so we do not overwrite it.
    hist_buf: Buffer,
    hist_buf_valid: bool,

    // None if we're on the new buffer, else the index of history
    cur_history_loc: Option<usize>,

    // Terminal is the interface editor uses to write to the actual terminal.
    term: Terminal<'a>,

    // The candidates to suggest (and the selected index), or none
    show_completions_hint: Option<(Vec<Candidate>, Option<usize>)>,
    // The word the completion menu was opened with, so backspacing back over
    // the filter can return the menu to the one it started with.
    completion_home_word: String,
    // How the completion menu is shown and driven.
    menu_style: MenuStyle,

    // Show autosuggestions based on history
    show_autosuggestions: bool,

    reverse_search: bool,
    forward_search: bool,
    buffer_changed: bool,

    history_subset_index: Vec<usize>,
    history_subset_loc: Option<usize>,

    autosuggestion: Option<Buffer>,

    history_fresh: bool,

    // The column moving up and down keeps (vim): the cursor after the last
    // move up or down, the column it wanted (usize::MAX the end of the line)
    // and the number of edits.  Used while the cursor and edits are the same
    // (in the same buffer).
    vertical_col: Option<(usize, usize, usize)>,

    // More input was already waiting when the current key was read (pasted
    // text or fast typing), see set_input_pending().
    input_pending: bool,
    // While a keymap repeats a command (a count, vi's .), see hold_display().
    display_held: bool,
    // Rows of the screen left to the program, see set_reserved_rows().
    reserved_rows: usize,
}

macro_rules! cur_buf_mut {
    ($s:expr) => {{
        $s.buffer_changed = true;
        match $s.cur_history_loc {
            Some(i) => {
                if !$s.hist_buf_valid {
                    $s.hist_buf.copy_buffer(&$s.history[i].into());
                    // Undo stays within this history entry.
                    $s.hist_buf.clear_actions();
                    $s.hist_buf_valid = true;
                }
                &mut $s.hist_buf
            }
            _ => &mut $s.new_buf,
        }
    }};
}

macro_rules! cur_buf {
    ($s:expr) => {
        match $s.cur_history_loc {
            Some(_) if $s.hist_buf_valid => &$s.hist_buf,
            _ => &$s.new_buf,
        }
    };
}

impl<'a> Editor<'a> {
    pub fn new(
        out: &'a mut dyn io::Write,
        prompt: Prompt,
        f: Option<ColorClosure>,
        history: &'a mut History,
        buf: &'a mut String,
        editor_rules: &'a dyn EditorRules,
    ) -> io::Result<Self> {
        Editor::new_with_init_buffer(out, prompt, f, history, buf, Buffer::new(), editor_rules)
    }

    pub fn new_with_init_buffer<B: Into<Buffer>>(
        out: &'a mut dyn io::Write,
        prompt: Prompt,
        f: Option<ColorClosure>,
        history: &'a mut History,
        buf: &'a mut String,
        buffer: B,
        editor_rules: &'a dyn EditorRules,
    ) -> io::Result<Self> {
        let mut term = Terminal::new(f, buf, out);
        let prompt = term.make_prompt(prompt)?;
        let mut ed = Editor {
            prompt,
            editor_rules,
            cursor: Cursor::new_with_divider(editor_rules),
            new_buf: buffer.into(),
            hist_buf: Buffer::new(),
            hist_buf_valid: false,
            cur_history_loc: None,
            history,
            show_completions_hint: None,
            completion_home_word: String::new(),
            menu_style: MenuStyle::default(),
            show_autosuggestions: true,
            term,
            reverse_search: false,
            forward_search: false,
            buffer_changed: false,
            history_subset_index: vec![],
            history_subset_loc: None,
            autosuggestion: None,
            history_fresh: false,
            vertical_col: None,
            input_pending: false,
            display_held: false,
            reserved_rows: 0,
        };

        if !ed.new_buf.is_empty() {
            ed.move_cursor_to_end_of_buffer()?;
        } else {
            ed.display_term()?;
        }
        Ok(ed)
    }

    pub fn set_closure(&mut self, closure: ColorClosure) -> &mut Self {
        self.term.set_closure(closure);
        self
    }

    pub fn use_closure(&mut self, use_closure: bool) {
        self.term.use_closure(use_closure)
    }

    fn is_search(&self) -> bool {
        self.reverse_search || self.forward_search
    }

    /// True during an incremental history search (Ctrl-R/Ctrl-S).
    pub fn is_searching(&self) -> bool {
        self.is_search()
    }

    fn clear_search(&mut self) {
        self.reverse_search = false;
        self.forward_search = false;
        self.history_subset_loc = None;
        self.history_subset_index.clear();
    }

    /// None if we're on the new buffer, else the index of history
    pub fn current_history_location(&self) -> Option<usize> {
        self.cur_history_loc
    }

    pub fn get_words_and_cursor_position(&self) -> (Vec<(usize, usize)>, CursorPosition) {
        self.cursor.get_words_and_cursor_position(cur_buf!(self))
    }

    pub fn history(&mut self) -> &mut History {
        self.history
    }

    pub fn cursor(&self) -> usize {
        self.cursor.curr_grapheme()
    }

    /// Set when more input is already waiting when a key is handled, i.e. the
    /// key is part of pasted text or typed ahead.  [`Context`](crate::Context)
    /// sets this before handing each key to the keymap.  Keymaps can use it to
    /// avoid treating pasted text as commands (the Vi esc sequence for
    /// instance).
    pub fn set_input_pending(&mut self, pending: bool) {
        self.input_pending = pending;
    }

    /// True if more input was waiting when the current key was read.
    pub fn is_input_pending(&self) -> bool {
        self.input_pending
    }

    /// Don't redraw while hold (a keymap repeating a command many times, so
    /// that it isn't drawn after each key); releasing it draws once.
    pub fn hold_display(&mut self, hold: bool) -> io::Result<()> {
        let was_held = std::mem::replace(&mut self.display_held, hold);
        if was_held && !hold {
            self.display_term()?;
        }
        Ok(())
    }

    /// Keep rows of the screen for the program using the editor (0 by default),
    /// a status line below it for instance.  The editor shows at most the rest
    /// (but at least one row) and scrolls a taller buffer in it.  Used from
    /// the next time the editor is drawn.
    ///
    /// The editor clears the screen from its first row down each time it is
    /// drawn, so anything below it has to be drawn again after that.  When the
    /// line is done all of it is written, also if it needs the reserved rows
    /// (see [`Editor::finish_line`]).
    ///
    /// For programs with their own input loop, [`Context`](crate::Context)
    /// does not reserve rows.
    pub fn set_reserved_rows(&mut self, rows: usize) {
        self.reserved_rows = rows;
    }

    /// Where the editor is on the screen since it was last drawn, to draw
    /// below it and put the cursor back.  Lines of a multi-line prompt before
    /// the last one are not counted.
    ///
    /// Only valid until the terminal is resized (it may wrap the rows again)
    /// and all 0 when the line is done or erased.
    pub fn screen_layout(&self) -> ScreenLayout {
        self.term.layout()
    }

    /// Erase the editor (and everything below it) from the screen and leave
    /// the terminal cursor at the start of its first row.  The buffer, cursor
    /// and history are not changed.
    ///
    /// The program can write whole lines there, they end up above the editor
    /// when [`Editor::display_term`] draws it again at the terminal cursor
    /// (which must be at the start of a row).
    ///
    /// The lines of a multi-line prompt before the last one are only written
    /// when the line starts, they are not erased.  Does nothing if the editor
    /// is not on the screen (it was erased or the line is done).
    pub fn erase_display(&mut self) -> io::Result<()> {
        self.term.erase()
    }

    /// Display the final state of the line (no autosuggestion or completions,
    /// cursor at the end) and move to the next line.  Used when the line is
    /// done (entered or aborted).  A history search in progress (aborted) is
    /// left as it is shown, the search prompt and the match.
    pub fn finish_line(&mut self) -> io::Result<()> {
        self.history_fresh = false;
        self.show_completions_hint = None;
        if self.is_search() {
            let prompt = self.get_prompt();
            let is_match = self.autosuggestion.is_some();
            let shown = match &self.autosuggestion {
                Some(m) => m.clone(),
                None => cur_buf!(self).clone(),
            };
            let metrics = Metrics::from_text(
                &prompt,
                &shown.to_string(),
                shown.num_graphemes(),
                util::terminal_width()?,
            );
            self.term.clear_after_cursor()?;
            self.term.set_max_rows(None);
            self.term.write_prompt(&prompt)?;
            self.term
                .show_lines(&shown, is_match.then_some(&shown), metrics, true)?;
            self.term.display(metrics, 0)?;
            self.clear_search();
        } else {
            // The cursor goes after the last char (also in vi normal mode).
            self.cursor.set_no_eol(false);
            self.cursor.move_cursor_to_end_of_line(cur_buf!(self));
            // All of it (also if taller than the screen, it scrolls) so the
            // whole line is left on the terminal, colored as it is now (not
            // the colors from before the last keys).
            let used = self.term.is_using_closure();
            self.term.use_closure(true);
            let res = self.display_term_inner(false, false);
            self.term.use_closure(used);
            res?;
        }
        self.term.write_newline()?;
        self.term.release_display();
        self.term.flush()
    }

    /// Handle the enter key, returns true if the line is done (the newline
    /// rule says to evaluate it) or false if a newline was inserted (or a
    /// completion list closed).
    pub fn handle_newline(&mut self) -> io::Result<bool> {
        Ok(self.enter()? == Enter::Done)
    }

    /// Handle the enter key, see [`Editor::handle_newline`].
    pub(crate) fn enter(&mut self) -> io::Result<Enter> {
        self.history_fresh = false;
        if self.is_search() {
            self.accept_autosuggestion()?;
        }
        self.clear_search();
        if self.show_completions_hint.is_some() {
            // The menu is open: Enter accepts the highlighted candidate (the
            // line is not run, the user presses Enter again to execute it).
            match self.menu_style {
                MenuStyle::InlineList => self.accept_completion()?,
                MenuStyle::MenuComplete => {
                    self.show_completions_hint = None;
                    self.display_term()?;
                }
            }
            return Ok(Enter::Other);
        }

        let buf = cur_buf_mut!(self);
        if self.editor_rules.evaluate_on_newline(buf) {
            self.finish_line()?;
            Ok(Enter::Done)
        } else {
            if self.cursor.no_eol {
                // Vi normal mode, the cursor is on a char (not typing): add a
                // line to the end.
                self.cursor.move_cursor_to_end_of_line(buf);
                self.cursor.insert_str_after_cursor(buf, "\n");
            } else {
                // At the cursor, a line can be added in the middle of the
                // buffer.
                self.cursor.insert_str_after_cursor(buf, "\n");
            }
            self.display_term()?;
            Ok(Enter::NewlineInserted)
        }
    }

    fn search_history_loc(&self) -> Option<usize> {
        self.history_subset_loc
            .and_then(|i| self.history_subset_index.get(i).cloned())
    }

    fn freshen_history(&mut self) {
        if !self.history_fresh && self.history.load_history(false).is_ok() {
            self.history_fresh = true;
            // The reload may have changed the number of history items.
            if self
                .cur_history_loc
                .is_some_and(|i| i >= self.history.len())
            {
                self.cur_history_loc = None;
                self.hist_buf_valid = false;
            }
            self.history_subset_index.clear();
            self.history_subset_loc = None;
        }
    }

    /// Refresh incremental search, either when started or when the buffer changes.
    fn refresh_search(&mut self, forward: bool) {
        let search_history_loc = self.search_history_loc();
        self.history_subset_index = self.history.search_index(&self.new_buf.to_string());
        if !self.history_subset_index.is_empty() {
            self.history_subset_loc = if forward {
                Some(0)
            } else {
                Some(self.history_subset_index.len() - 1)
            };
            if let Some(target_loc) = search_history_loc {
                for (i, history_loc) in self.history_subset_index.iter().enumerate() {
                    if target_loc <= *history_loc {
                        if forward || target_loc == *history_loc || i == 0 {
                            self.history_subset_loc = Some(i);
                        } else {
                            self.history_subset_loc = Some(i - 1);
                        }
                        break;
                    }
                }
            }
        } else {
            self.history_subset_loc = None;
        }

        self.reverse_search = !forward;
        self.forward_search = forward;
        self.cur_history_loc = None;
        self.hist_buf_valid = false;
        self.buffer_changed = false;
    }

    /// Begin or continue a search through history.  If forward is true then start at top (or
    /// current_history_loc if set). If started with forward true then incremental search goes
    /// forward (top to bottom) other wise reverse (bottom to top).  It is valid to continue a
    /// search with forward changed (i.e. reverse search direction for one result).
    pub fn search(&mut self, forward: bool) -> io::Result<()> {
        if !self.is_search() {
            self.freshen_history();
            self.refresh_search(forward);
        } else if !self.history_subset_index.is_empty() {
            self.history_subset_loc = if let Some(p) = self.history_subset_loc {
                if forward {
                    if p < self.history_subset_index.len() - 1 {
                        Some(p + 1)
                    } else {
                        Some(0)
                    }
                } else if p > 0 {
                    Some(p - 1)
                } else {
                    Some(self.history_subset_index.len() - 1)
                }
            } else {
                None
            };
        }
        self.display_term()?;
        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.term.flush()
    }

    /// Attempts to undo an action on the current buffer.
    ///
    /// Returns `Ok(true)` if an action was undone.
    /// Returns `Ok(false)` if there was no action to undo.
    pub fn undo(&mut self) -> Option<usize> {
        cur_buf_mut!(self).undo()
    }

    pub fn redo(&mut self) -> Option<usize> {
        cur_buf_mut!(self).redo()
    }

    /// Inserts characters from internal register to the right or the left of the cursor, moving the
    /// cursor to the last character inserted.
    pub fn paste(&mut self, right: bool, count: usize) -> io::Result<()> {
        self.cursor.insert_around(cur_buf_mut!(self), right, count);
        self.display_term()
    }

    pub fn revert(&mut self) -> io::Result<bool> {
        let did = cur_buf_mut!(self).revert();
        if did {
            self.move_cursor_to_end_of_buffer()?;
        } else {
            self.display_term()?;
        }
        Ok(did)
    }

    pub fn skip_completions_hint(&mut self) {
        self.show_completions_hint = None;
    }

    /// Set how the completion menu is shown and driven (see [`MenuStyle`]).
    pub fn set_menu_style(&mut self, style: MenuStyle) {
        self.menu_style = style;
    }

    /// True while a completion menu is open.
    pub fn completion_menu_open(&self) -> bool {
        self.show_completions_hint.is_some()
    }

    /// The current [`MenuStyle`].
    pub fn menu_style(&self) -> MenuStyle {
        self.menu_style
    }

    /// The completion key (Tab).  With no menu open it gets the candidates and
    /// either inserts (none, one, or a common prefix that extends the word) or
    /// opens the menu; with a menu open it moves the highlight (InlineList) or
    /// cycles the word (MenuComplete).
    pub fn complete(&mut self, handler: &mut dyn Completer) -> io::Result<()> {
        handler.on_event(Event::new(self, EventKind::BeforeComplete));

        if self.menu_style == MenuStyle::MenuComplete {
            return self.complete_menu_complete(handler);
        }

        if let Some((completions, i)) = self.show_completions_hint.take() {
            // The menu is open: move the highlight forward (wrapping).
            let next = i.map_or(0, |i| (i + 1) % completions.len());
            self.show_completions_hint = Some((completions, Some(next)));
            return self.display_term();
        }

        self.open_or_insert_completion(handler)
    }

    /// [`MenuStyle::MenuComplete`]: with a menu open, replace the word with the
    /// next candidate (wrapping); otherwise open or insert as [`Editor::complete`].
    fn complete_menu_complete(&mut self, handler: &mut dyn Completer) -> io::Result<()> {
        if let Some((completions, i_in)) = self.show_completions_hint.take() {
            let i = i_in.map_or(0, |i| (i + 1) % completions.len());

            match i_in {
                Some(x) if cur_buf!(self) == &Buffer::from(completions[x].text.as_str()) => {
                    self.cursor.reset(cur_buf_mut!(self));
                }
                _ => self.delete_word_before_cursor_no_display(),
            }
            self.cursor
                .insert_str_after_cursor(cur_buf_mut!(self), &completions[i].text);

            self.show_completions_hint = Some((completions, Some(i)));
            return self.display_term();
        }

        self.open_or_insert_completion(handler)
    }

    /// Get the candidates for the word before the cursor and insert (none, one,
    /// or a common prefix that extends the word) or open the menu with the
    /// first candidate highlighted.
    fn open_or_insert_completion(&mut self, handler: &mut dyn Completer) -> io::Result<()> {
        let (word, completions) = {
            let word_range = self.get_word_before_cursor(false);
            let buf = cur_buf_mut!(self);

            let word = match word_range {
                Some((start, end)) => buf.range_graphemes(start, end).slice(),
                None => "",
            };

            let mut completions = handler.completions(word);
            completions.sort_by(|a, b| a.text.cmp(&b.text));
            completions.dedup_by(|a, b| a.text == b.text);
            (word, completions)
        };
        // Remember the word this completion is for: backspacing back over the
        // filter returns the menu to it (see refilter_completion).
        self.completion_home_word = word.to_string();

        if completions.is_empty() {
            // Do nothing.
            self.show_completions_hint = None;
            Ok(())
        } else if completions.len() == 1 {
            self.show_completions_hint = None;
            self.delete_word_before_cursor_no_display();
            self.insert_str_after_cursor(completions[0].text.as_ref())
        } else {
            let common_prefix = util::find_longest_common_prefix(
                &completions
                    .iter()
                    .map(|x| x.text.chars().collect())
                    .collect::<Vec<Vec<char>>>()[..],
            );

            if let Some(p) = common_prefix {
                let s = p.iter().cloned().collect::<String>();

                if s.len() > word.len() && s.starts_with(word) {
                    self.delete_word_before_cursor_no_display();
                    return self.insert_str_after_cursor(s.as_ref());
                }
            }

            // Open the menu.  InlineList highlights the first candidate; the
            // MenuComplete cycle starts with no highlight (its first step
            // inserts the first candidate).
            let initial = match self.menu_style {
                MenuStyle::InlineList => Some(0),
                MenuStyle::MenuComplete => None,
            };
            self.show_completions_hint = Some((completions, initial));
            self.display_term()?;

            Ok(())
        }
    }

    /// Move the highlight by `delta` candidates (wrapping) and redraw the menu.
    /// Does nothing if no menu is open.
    pub fn move_completion(&mut self, delta: isize) -> io::Result<()> {
        if let Some((completions, i)) = self.show_completions_hint.as_mut() {
            let len = completions.len() as isize;
            let cur = (*i).unwrap_or(0) as isize;
            let next = ((cur + delta) % len + len) % len;
            *i = Some(next as usize);
            self.display_term()
        } else {
            Ok(())
        }
    }

    /// Insert the highlighted candidate (replacing the word being completed),
    /// close the menu and redraw.  This does not end the line: the caller still
    /// has to send Enter to run it.
    pub fn accept_completion(&mut self) -> io::Result<()> {
        if let Some((completions, i)) = self.show_completions_hint.take() {
            let i = i.unwrap_or(0);
            self.delete_word_before_cursor_no_display();
            self.insert_str_after_cursor(completions[i].text.as_ref())?;
            self.display_term()
        } else {
            Ok(())
        }
    }

    /// Close the menu without changing the line.
    pub fn close_completion(&mut self) -> io::Result<()> {
        if self.show_completions_hint.take().is_some() {
            self.display_term()
        } else {
            Ok(())
        }
    }

    /// Re-query the completer for the word before the cursor and refresh the
    /// open menu, so typing narrows the list and backspace widens it again
    /// (live filtering).  The first candidate is highlighted.  Backspacing back
    /// over everything returns the menu to the one it started with (the full
    /// list, when it was opened on an empty word); otherwise the menu closes
    /// when there is no word or nothing matches.  Does nothing if no menu is
    /// open.  Only meaningful for [`MenuStyle::InlineList`].
    pub fn refilter_completion(&mut self, handler: &mut dyn Completer) -> io::Result<()> {
        if self.show_completions_hint.is_none() {
            return Ok(());
        }
        let completions = match self.get_word_before_cursor(false) {
            Some((start, end)) => {
                // Copy the word out so the buffer borrow ends before the
                // completer (and the menu below) is touched.
                let word = {
                    let buf = cur_buf!(self);
                    buf.range_graphemes(start, end).slice().to_string()
                };
                let mut completions = handler.completions(word.as_str());
                completions.sort_by(|a, b| a.text.cmp(&b.text));
                completions.dedup_by(|a, b| a.text == b.text);
                completions
            }
            // No word before the cursor.  On an empty buffer that was opened on
            // an empty word, backing over everything returns to the menu it
            // started with (the full list); otherwise (a word finished with a
            // space, or backing over a non-empty word) close.
            None if cur_buf!(self).is_empty() && self.completion_home_word.is_empty() => {
                let mut completions = handler.completions("");
                completions.sort_by(|a, b| a.text.cmp(&b.text));
                completions.dedup_by(|a, b| a.text == b.text);
                completions
            }
            None => Vec::new(),
        };
        if completions.is_empty() {
            self.show_completions_hint = None;
            return self.display_term();
        }
        self.show_completions_hint = Some((completions, Some(0)));
        self.display_term()
    }

    fn get_word_before_cursor(&self, ignore_space_before_cursor: bool) -> Option<(usize, usize)> {
        let (words, pos) = self.get_words_and_cursor_position();
        match pos {
            CursorPosition::InWord(i) => Some(words[i]),
            CursorPosition::InSpace(Some(i), _) => {
                if ignore_space_before_cursor {
                    Some(words[i])
                } else {
                    None
                }
            }
            CursorPosition::InSpace(None, _) => None,
            CursorPosition::OnWordLeftEdge(i) => {
                if ignore_space_before_cursor && i > 0 {
                    Some(words[i - 1])
                } else {
                    None
                }
            }
            CursorPosition::OnWordRightEdge(i) => Some(words[i]),
        }
    }

    /// Deletes the word preceding the cursor.
    /// If `ignore_space_before_cursor` is true and there is space directly before the cursor,
    /// this method ignores that space until it finds a word.
    /// If `ignore_space_before_cursor` is false and there is space directly before the cursor,
    /// nothing is deleted.
    pub fn delete_word_before_cursor(
        &mut self,
        ignore_space_before_cursor: bool,
    ) -> io::Result<()> {
        if let Some((start, _)) = self.get_word_before_cursor(ignore_space_before_cursor) {
            self.cursor.delete_until_cursor(cur_buf_mut!(self), start);
        }
        self.display_term()
    }

    /// Delete the word before the cursor (if the cursor is on it) for
    /// completion, the caller updates the display.
    fn delete_word_before_cursor_no_display(&mut self) {
        if let Some((start, _)) = self.get_word_before_cursor(false) {
            self.cursor.delete_until_cursor(cur_buf_mut!(self), start);
        }
    }

    /// Clears the screen then prints the prompt and current buffer.
    pub fn clear(&mut self) -> io::Result<()> {
        self.term.clear()?;
        self.clear_search();
        self.display_term()
    }

    /// Move to the previous line of a multi-line buffer, on the first line
    /// move up (backwards) in history.
    pub fn move_up(&mut self) -> io::Result<()> {
        if self.is_search() {
            self.search(false)
        } else if self.line_start() > 0 {
            let start = self.line_start_of(self.line_start() - 1);
            self.move_to_column_in_line(start)
        } else {
            let old_loc = self.cur_history_loc;
            self.freshen_history();
            if self.new_buf.num_graphemes() > 0 {
                match self.history_subset_loc {
                    Some(i) if i > 0 => {
                        self.history_subset_loc = Some(i - 1);
                        self.cur_history_loc = Some(self.history_subset_index[i - 1]);
                    }
                    None => {
                        self.history_subset_index =
                            self.history.get_history_subset(&self.new_buf.to_string());
                        if !self.history_subset_index.is_empty() {
                            self.history_subset_loc = Some(self.history_subset_index.len() - 1);
                            self.cur_history_loc = Some(
                                self.history_subset_index[self.history_subset_index.len() - 1],
                            );
                        }
                    }
                    _ => (),
                }
            } else {
                match self.cur_history_loc {
                    Some(i) if i > 0 => self.cur_history_loc = Some(i - 1),
                    None if !self.history.is_empty() => {
                        self.cur_history_loc = Some(self.history.len() - 1)
                    }
                    _ => (),
                }
            }
            self.show_history_loc(old_loc)
        }
    }

    /// Show the history entry moved to (or the new buffer) with the cursor at
    /// the end, if there was no entry to move to (from old_loc) keep the
    /// buffer, its edits and the cursor.
    fn show_history_loc(&mut self, old_loc: Option<usize>) -> io::Result<()> {
        if self.cur_history_loc == old_loc {
            return self.display_term();
        }
        self.hist_buf_valid = false;
        self.vertical_col = None;
        cur_buf_mut!(self);
        self.move_cursor_to_end_of_buffer()
    }

    /// Move to the next line of a multi-line buffer, on the last line move
    /// down (forwards) in history, or to the new buffer if we reach the end of
    /// history.
    pub fn move_down(&mut self) -> io::Result<()> {
        if self.is_search() {
            self.search(true)
        } else if self.line_end() < cur_buf!(self).num_graphemes() {
            let start = self.line_end() + 1;
            self.move_to_column_in_line(start)
        } else {
            let old_loc = self.cur_history_loc;
            if self.new_buf.num_graphemes() > 0 {
                if let Some(i) = self.history_subset_loc {
                    if i + 1 < self.history_subset_index.len() {
                        self.history_subset_loc = Some(i + 1);
                        self.cur_history_loc = Some(self.history_subset_index[i + 1]);
                    } else {
                        self.cur_history_loc = None;
                        self.history_subset_loc = None;
                        self.history_subset_index.clear();
                        self.history_fresh = false;
                    }
                }
            } else {
                match self.cur_history_loc.take() {
                    Some(i) if i + 1 < self.history.len() => self.cur_history_loc = Some(i + 1),
                    _ => self.history_fresh = false,
                }
            }
            self.show_history_loc(old_loc)
        }
    }

    /// Moves to the start of history (ie. the earliest history entry).
    pub fn move_to_start_of_history(&mut self) -> io::Result<()> {
        self.hist_buf_valid = false;
        self.vertical_col = None;
        if self.history.is_empty() {
            self.cur_history_loc = None;
            self.hist_buf_valid = false;
            self.display_term()
        } else {
            self.cur_history_loc = Some(0);
            self.hist_buf_valid = false;
            cur_buf_mut!(self);
            self.move_cursor_to_end_of_buffer()
        }
    }

    /// Moves to the end of history (ie. the new buffer).
    pub fn move_to_end_of_history(&mut self) -> io::Result<()> {
        self.hist_buf_valid = false;
        self.vertical_col = None;
        if self.cur_history_loc.is_some() {
            self.cur_history_loc = None;
            self.hist_buf_valid = false;
            self.move_cursor_to_end_of_buffer()
        } else {
            self.display_term()
        }
    }

    pub fn flip_case(&mut self) -> io::Result<()> {
        let cursor = self.cursor();
        let buf_mut = cur_buf_mut!(self);
        let str = buf_mut.grapheme_after(cursor).map(String::from);
        if let Some(str) = str {
            let mut c = str.chars();
            match c.next() {
                // (the register is kept)
                Some(f) if f.is_lowercase() => {
                    buf_mut.remove_keep_register(cursor, cursor + 1);
                    self.insert_str_after_cursor(
                        &(f.to_uppercase().collect::<String>() + c.as_str()),
                    )
                }
                Some(f) if f.is_uppercase() => {
                    buf_mut.remove_keep_register(cursor, cursor + 1);
                    self.insert_str_after_cursor(
                        &(f.to_lowercase().collect::<String>() + c.as_str()),
                    )
                }
                _ => self.move_cursor_right(1),
            }
        } else {
            self.move_cursor_right(1)
        }
    }

    /// Inserts a string directly after the cursor, moving the cursor to the right.
    ///
    /// Note: it is more efficient to call `insert_chars_after_cursor()` directly.
    pub fn insert_str_after_cursor(&mut self, s: &str) -> io::Result<()> {
        self.cursor.insert_str_after_cursor(cur_buf_mut!(self), s);
        self.display_term()
    }

    /// Insert pasted text at the cursor as text (newlines and tabs are not
    /// commands).  Carriage returns become newlines, other control chars
    /// (except tab) and trailing newlines are removed.  It is one undo step.
    pub fn insert_pasted(&mut self, text: &str) -> io::Result<()> {
        let text = util::clean_paste(text);
        if text.is_empty() {
            // Nothing to insert, the display may still change (a completion
            // list closed by the paste).
            return self.display_term();
        }
        self.insert_str_after_cursor(&text)
    }

    /// Inserts a character directly after the cursor, moving the cursor to the right.
    pub fn insert_after_cursor(&mut self, c: char) -> io::Result<()> {
        self.cursor.insert_char_after_cursor(cur_buf_mut!(self), c);
        self.display_term()
    }

    /// Inserts characters directly after the cursor, moving the cursor to the right.
    pub fn insert_chars_after_cursor(&mut self, cs: &[char]) -> io::Result<()> {
        self.cursor
            .insert_chars_after_cursor(cur_buf_mut!(self), cs);
        self.display_term()
    }

    /// Deletes the character directly before the cursor, moving the cursor to the left.
    /// If the cursor is at the start of the line, nothing happens.
    pub fn delete_before_cursor(&mut self) -> io::Result<()> {
        self.cursor.delete_before_cursor(cur_buf_mut!(self));
        self.display_term()
    }

    /// Deletes the character directly after the cursor. The cursor does not move.
    /// If the cursor is at the end of the line, nothing happens.
    pub fn delete_after_cursor(&mut self) -> io::Result<()> {
        self.cursor.delete_after_cursor(cur_buf_mut!(self));
        self.display_term()
    }

    /// Deletes every character preceding the cursor until the beginning of the line.
    pub fn delete_all_before_cursor(&mut self) -> io::Result<()> {
        self.cursor.delete_all_before_cursor(cur_buf_mut!(self));
        self.display_term()
    }

    /// Yanks every character after the cursor until the end of the line.
    pub fn yank_all_after_cursor(&mut self) -> io::Result<()> {
        self.cursor.yank_all_after_cursor(cur_buf_mut!(self));
        self.display_term()
    }

    /// Deletes every character after the cursor until the end of the line.
    pub fn delete_all_after_cursor(&mut self) -> io::Result<()> {
        self.cursor.delete_all_after_cursor(cur_buf_mut!(self));
        self.display_term()
    }

    /// Yanks every character from the cursor until the given position.
    pub fn yank_until(&mut self, position: usize) -> io::Result<()> {
        self.cursor.yank_until(cur_buf_mut!(self), position);
        self.display_term()
    }

    /// Deletes every character from the cursor until the given position. Does not register as an
    /// action in the undo/redo buffer or in the buffer's register.
    ///
    /// Note that this will confuse undo/redo if there are recorded changes
    /// after the deleted text, see [`Editor::delete_until_keep_register`].
    pub fn delete_until_silent(&mut self, position: usize) -> io::Result<()> {
        self.cursor
            .delete_until_silent(cur_buf_mut!(self), position);
        self.display_term()
    }

    /// Deletes every character from the cursor until the given position.  The
    /// deletion can be undone but the deleted text does not go into the
    /// register (paste buffer).
    pub fn delete_until_keep_register(&mut self, position: usize) -> io::Result<()> {
        self.cursor
            .delete_until_keep_register(cur_buf_mut!(self), position);
        self.display_term()
    }

    /// Deletes every character from the cursor until the given position.
    pub fn delete_until(&mut self, position: usize) -> io::Result<()> {
        self.cursor.delete_until(cur_buf_mut!(self), position);
        self.display_term()
    }

    /// Yanks every character from the cursor until the given position, inclusive.
    pub fn yank_until_inclusive(&mut self, position: usize) -> io::Result<()> {
        self.cursor
            .yank_until_inclusive(cur_buf_mut!(self), position);
        self.display_term()
    }

    /// Deletes every character from the cursor until the given position, inclusive.
    pub fn delete_until_inclusive(&mut self, position: usize) -> io::Result<()> {
        self.cursor
            .delete_until_inclusive(cur_buf_mut!(self), position);
        self.display_term()
    }

    /// Moves the cursor to the left by `count` characters.
    /// The cursor will not go past the start of the buffer.
    pub fn move_cursor_left(&mut self, count: usize) -> io::Result<()> {
        self.cursor.move_cursor_left(count);
        self.display_term()
    }

    /// Moves the cursor to the right by `count` characters.
    /// The cursor will not go past the end of the buffer.
    pub fn move_cursor_right(&mut self, count: usize) -> io::Result<()> {
        self.cursor.move_cursor_right(cur_buf!(self), count);
        self.display_term()
    }

    /// Moves the cursor to `pos`. If `pos` is past the end of the buffer, it will be clamped.
    pub fn move_cursor_to(&mut self, pos: usize) -> io::Result<()> {
        self.cursor.move_cursor_to(cur_buf!(self), pos);
        self.display_term()
    }

    /// Start (grapheme index) of the line containing idx (lines of a
    /// multi-line buffer).
    pub fn line_start_of(&self, idx: usize) -> usize {
        let buf = cur_buf!(self);
        let mut i = idx.min(buf.num_graphemes());
        while i > 0 && !is_newline(buf.grapheme_before(i)) {
            i -= 1;
        }
        i
    }

    /// End of the line containing idx: the index of its newline or the end of
    /// the buffer.
    pub fn line_end_of(&self, idx: usize) -> usize {
        let buf = cur_buf!(self);
        let len = buf.num_graphemes();
        let mut i = idx.min(len);
        while i < len && !is_newline(buf.grapheme_after(i)) {
            i += 1;
        }
        i
    }

    /// Start (grapheme index) of the line the cursor is on (lines of a
    /// multi-line buffer).
    pub fn line_start(&self) -> usize {
        self.line_start_of(self.cursor.curr_grapheme())
    }

    /// End of the line the cursor is on: the index of its newline or the end
    /// of the buffer.
    pub fn line_end(&self) -> usize {
        self.line_end_of(self.cursor.curr_grapheme())
    }

    /// Move to the line starting at start, to the same display column as the
    /// cursor (or the end of the line if it is shorter).
    fn move_to_column_in_line(&mut self, start: usize) -> io::Result<()> {
        let buf = cur_buf!(self);
        let (cursor, len) = (self.cursor.curr_grapheme(), buf.num_actions());
        let col = match self.vertical_col {
            Some((at, col, at_len)) if at == cursor && at_len == len => col,
            _ => util::text_width(buf.range(self.line_start(), cursor)),
        };
        let end = self.line_end_of(start);
        let mut pos = start;
        let mut width = 0;
        for g in buf.range_graphemes(start, end) {
            let gw = util::text_width(g);
            if width + gw > col {
                break;
            }
            width += gw;
            pos += 1;
        }
        self.cursor.move_cursor_to(buf, pos);
        // after the display moved it off the end of the line (vi)
        let res = self.display_term();
        self.vertical_col = Some((self.cursor.curr_grapheme(), col, len));
        res
    }

    /// Moving up or down starts from the cursor's column (not the column of
    /// the moves before).
    pub(crate) fn forget_column(&mut self) {
        self.vertical_col = None;
    }

    /// Moving up or down goes to the end of the lines (until the cursor is
    /// moved some other way), vi's `$`.
    pub fn keep_end_of_line(&mut self) {
        let len = cur_buf!(self).num_actions();
        self.vertical_col = Some((self.cursor.curr_grapheme(), usize::MAX, len));
    }

    /// Moves the cursor to the start of the line (of a multi-line buffer).
    pub fn move_cursor_to_start_of_line(&mut self) -> io::Result<()> {
        let start = self.line_start();
        self.cursor.move_cursor_to(cur_buf!(self), start);
        self.display_term()
    }

    /// Moves the cursor to the first non-blank char of the line.
    pub fn move_cursor_to_first_non_blank(&mut self) -> io::Result<()> {
        let buf = cur_buf!(self);
        let (start, end) = (self.line_start(), self.line_end());
        let blanks = buf
            .range_graphemes(start, end)
            .take_while(|g| *g == " " || *g == "\t")
            .count();
        self.cursor.move_cursor_to(buf, start + blanks);
        self.display_term()
    }

    /// Moves the cursor to the end of the line (of a multi-line buffer), in
    /// vi normal mode to the last char of the line.
    pub fn move_cursor_to_end_of_line(&mut self) -> io::Result<()> {
        let (start, mut end) = (self.line_start(), self.line_end());
        if self.cursor.no_eol && end > start {
            end -= 1;
        }
        self.cursor.move_cursor_to(cur_buf!(self), end);
        self.display_term()
    }

    /// Moves the cursor to the start of the buffer.
    pub fn move_cursor_to_start_of_buffer(&mut self) -> io::Result<()> {
        self.cursor.move_cursor_to(cur_buf!(self), 0);
        self.display_term()
    }

    /// Moves the cursor to the end of the buffer.
    pub fn move_cursor_to_end_of_buffer(&mut self) -> io::Result<()> {
        self.cursor.move_cursor_to_end_of_line(cur_buf!(self));
        self.display_term()
    }

    /// Deletes from the cursor to the end of the line (not the newline).
    pub fn delete_to_end_of_line(&mut self) -> io::Result<()> {
        let end = self.line_end();
        self.delete_until(end)
    }

    /// Deletes from the start of the line to the cursor.
    pub fn delete_to_start_of_line(&mut self) -> io::Result<()> {
        let start = self.line_start();
        self.delete_until(start)
    }

    /// Kill (delete) to the end of the line, at the end of a line delete the
    /// newline (joins the next line).
    pub fn kill_line(&mut self) -> io::Result<()> {
        let end = self.line_end();
        if end == self.cursor.curr_grapheme() && end < cur_buf!(self).num_graphemes() {
            self.delete_until(end + 1)
        } else {
            self.delete_until(end)
        }
    }

    /// Kill (delete) to the start of the line, at the start of a line delete
    /// the newline before it (joins the previous line).
    pub fn backward_kill_line(&mut self) -> io::Result<()> {
        let start = self.line_start();
        if start == self.cursor.curr_grapheme() && start > 0 {
            self.delete_until(start - 1)
        } else {
            self.delete_until(start)
        }
    }

    /// Insert a newline at the cursor (does not end the line).
    pub fn insert_newline(&mut self) -> io::Result<()> {
        self.insert_after_cursor('\n')
    }

    pub fn curr_char(&self) -> Option<&str> {
        let buf = cur_buf!(self);
        buf.grapheme_after(self.cursor.curr_grapheme())
    }

    pub fn is_cursor_at_beginning_of_word_or_line(&self) -> bool {
        self.cursor.is_at_beginning_of_word_or_line(cur_buf!(self))
    }

    pub fn is_cursor_at_end_of_line(&self) -> bool {
        self.cursor.is_at_end_of_line(cur_buf!(self))
    }

    ///  Returns a reference to the current buffer being edited.
    /// This may be the new buffer or a buffer from history.
    pub fn current_buffer(&self) -> &Buffer {
        cur_buf!(self)
    }

    ///  Returns a mutable reference to the current buffer being edited.
    /// This may be the new buffer or a buffer from history.
    pub fn current_buffer_mut(&mut self) -> &mut Buffer {
        cur_buf_mut!(self)
    }

    /// Accept autosuggestion and copy its content into current buffer
    pub fn accept_autosuggestion(&mut self) -> io::Result<()> {
        if self.show_autosuggestions {
            {
                let autosuggestion = self.autosuggestion.clone();
                let search = self.is_search();
                let buf = self.current_buffer_mut();
                match autosuggestion {
                    Some(ref x) if search => {
                        buf.copy_buffer(x);
                    }
                    Some(ref x) => {
                        buf.append_buffer(x);
                    }
                    None => (),
                }
            }
        }
        self.clear_search();
        self.move_cursor_to_end_of_buffer()
    }

    /// Returns current auto suggestion, for history search this is the current match if not
    /// searching the first history entry to start with current text (reverse order).
    /// Return None if nothing found.
    fn current_autosuggestion(&mut self) -> Option<Buffer> {
        // If we are editing a previous history item no autosuggestion.
        if self.hist_buf_valid || self.new_buf.num_graphemes() == 0 {
            return None;
        }
        let context_history = &self.history;
        let autosuggestion = if self.is_search() {
            self.search_history_loc().map(|i| &context_history[i])
        } else if self.show_autosuggestions {
            self.cur_history_loc
                .map(|i| &context_history[i])
                .or_else(|| {
                    context_history
                        .get_newest_match(Some(context_history.len()), &self.new_buf.to_string())
                        .map(|i| &context_history[i])
                })
        } else {
            None
        };
        autosuggestion.map(|hist| hist.into())
    }

    pub fn is_currently_showing_autosuggestion(&self) -> bool {
        self.autosuggestion.is_some()
    }

    /// Override the prompt for incremental search if needed.
    fn get_prompt(&self) -> String {
        if self.is_search() {
            // If we are searching override prompt to search prompt.
            let (hplace, color) = if self.history_subset_index.is_empty() {
                (0, color::Red.fg_str())
            } else {
                (
                    self.history_subset_loc.unwrap_or(0) + 1,
                    color::Green.fg_str(),
                )
            };
            let prefix = self.prompt.prefix();
            let suffix = self.prompt.suffix();
            // The prompt is a single line, show newlines in the search term
            // escaped.
            let term = self
                .current_buffer()
                .to_string()
                .replace('\n', "\\n")
                .replace('\r', "\\r")
                .replace('\t', "\\t");
            format!(
                "{}(search)'{}{}{}` ({}/{}):{} ",
                prefix,
                color,
                term,
                color::Reset.fg_str(),
                hplace,
                self.history_subset_index.len(),
                suffix
            )
        } else {
            self.prompt.to_string()
        }
    }

    pub fn set_no_eol(&mut self, no_eol: bool) {
        self.cursor.set_no_eol(no_eol);
    }

    fn display_term_with_autosuggest(&mut self, show_autosuggest: bool) -> io::Result<()> {
        self.display_term_inner(show_autosuggest, true)
    }

    /// Display the prompt and buffer, if clip and they are taller than the
    /// screen only the rows around the cursor.
    fn display_term_inner(&mut self, show_autosuggest: bool, clip: bool) -> io::Result<()> {
        let prompt = self.get_prompt();
        let buf = cur_buf!(self);
        let is_search = self.is_search();
        let autosuggestion = if show_autosuggest {
            self.autosuggestion.as_ref()
        } else {
            None
        };

        self.cursor.pre_display_adjustment(buf);
        let metrics = Metrics::new(&prompt, buf, &self.cursor, autosuggestion)?;
        self.term.clear_after_cursor()?;
        // Keep the completion list (and the line) on the screen, the display
        // can not move the cursor above the top of the screen.
        let (_, term_rows) = util::terminal_size()?;
        let term_rows = term_rows.saturating_sub(self.reserved_rows);
        let mut max_completion_rows = term_rows.saturating_sub(metrics.num_rows()).max(1);
        if clip && metrics.num_rows() + max_completion_rows > term_rows {
            // The line is clipped, it needs two rows (one spare, see
            // Terminal::display).
            max_completion_rows = term_rows.saturating_sub(2);
        }
        if max_completion_rows == 0 {
            // No room to show a completion list, do not keep a hidden one
            // (Tab would cycle through it unseen and Enter close it).
            self.show_completions_hint = None;
        }
        let completion_lines = self
            .term
            .maybe_write_completions(self.show_completions_hint.as_ref(), max_completion_rows)?;
        self.term
            .set_max_rows(clip.then(|| term_rows.saturating_sub(completion_lines).max(1)));

        // Write the prompt
        self.term.write_prompt(&prompt)?;

        self.term
            .show_lines(buf, autosuggestion, metrics, is_search)?;

        self.term.display(metrics, completion_lines)?;

        Ok(())
    }

    /// Deletes the displayed prompt and buffer, replacing them with the current prompt and buffer
    pub fn display_term(&mut self) -> io::Result<()> {
        if self.display_held {
            return Ok(());
        }
        if self.is_search() && self.buffer_changed {
            // Refresh incremental search.
            let forward = self.forward_search;
            self.refresh_search(forward);
        }
        self.autosuggestion = self.current_autosuggestion();

        self.display_term_with_autosuggest(true)
    }

    /// Modifies the prompt prefix.
    /// Useful to reflect a keybinding mode (vi insert/normal for instance).
    pub fn set_prompt_prefix<P: Into<String>>(&mut self, prefix: P) {
        self.prompt.prefix = Some(prefix.into());
    }

    /// Clears the prompt prefix.
    /// Useful to reflect a keybinding mode (vi insert/normal for instance).
    pub fn clear_prompt_prefix(&mut self) {
        self.prompt.prefix = None;
    }

    /// Modifies the prompt suffix.
    /// Useful to reflect a keybinding mode (vi insert/normal for instance).
    pub fn set_prompt_suffix<S: Into<String>>(&mut self, suffix: S) {
        self.prompt.suffix = Some(suffix.into());
    }

    /// Clears the prompt prefix.
    /// Useful to reflect a keybinding mode (vi insert/normal for instance).
    pub fn clear_prompt_suffix(&mut self) {
        self.prompt.suffix = None;
    }
}

impl<'a> From<Editor<'a>> for String {
    fn from(ed: Editor<'a>) -> String {
        match ed.cur_history_loc {
            Some(i) => {
                if ed.hist_buf_valid {
                    ed.hist_buf
                } else {
                    ed.history[i].into()
                }
            }
            _ => ed.new_buf,
        }
        .into()
    }
}

#[cfg(test)]
mod tests {
    use crate::prompt::Prompt;
    use crate::{DefaultEditorRules, History};

    use super::*;

    #[test]
    /// test undoing delete_all_after_cursor
    fn delete_all_after_cursor_undo() {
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

        ed.insert_str_after_cursor("delete all of this").unwrap();
        ed.move_cursor_to_start_of_line().unwrap();
        ed.delete_all_after_cursor().unwrap();
        ed.undo().unwrap();
        assert_eq!(String::from(ed), "delete all of this");
    }

    #[test]
    fn move_cursor_multiline() {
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
        ed.insert_str_after_cursor("let\\").unwrap();
        assert_eq!(ed.cursor(), 4);
        let done = ed.handle_newline();
        assert!(!done.unwrap());
        ed.insert_str_after_cursor("\\\n").unwrap();
        assert_eq!(ed.cursor(), 7);
        let done = ed.handle_newline();
        assert!(done.unwrap());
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
        ed.insert_str_after_cursor("let").unwrap();
        assert_eq!(ed.cursor(), 3);

        ed.move_cursor_left(1).unwrap();
        assert_eq!(ed.cursor(), 2);

        ed.insert_after_cursor('f').unwrap();
        assert_eq!(ed.cursor(), 3);
        assert_eq!(String::from(ed), "left");
    }

    #[test]
    fn test_handle_newline() {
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

        ed.insert_str_after_cursor("oneline").unwrap();
        assert_eq!(ed.cursor(), 7);

        let done = ed.handle_newline();
        assert!(done.unwrap());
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
        ed.insert_str_after_cursor("right").unwrap();
        assert_eq!(ed.cursor(), 5);

        ed.move_cursor_left(2).unwrap();
        ed.move_cursor_right(1).unwrap();
        assert_eq!(ed.cursor(), 4);
    }

    #[test]
    fn delete_until_backwards() {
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
        ed.insert_str_after_cursor("right").unwrap();
        assert_eq!(ed.cursor(), 5);

        ed.delete_until(0).unwrap();
        assert_eq!(ed.cursor(), 0);
        assert_eq!(String::from(ed), "");
    }

    #[test]
    fn delete_until_forwards() {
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
        ed.insert_str_after_cursor("right").unwrap();
        ed.move_cursor_to_start_of_line().unwrap();

        ed.delete_until(5).unwrap();
        assert_eq!(ed.cursor(), 0);
        assert_eq!(String::from(ed), "");
    }

    #[test]
    fn delete_until() {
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
        ed.insert_str_after_cursor("right").unwrap();
        ed.move_cursor_left(1).unwrap();

        ed.delete_until(1).unwrap();
        assert_eq!(ed.cursor(), 1);
        assert_eq!(String::from(ed), "rt");
    }

    #[test]
    fn delete_until_inclusive() {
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
        ed.insert_str_after_cursor("right").unwrap();
        ed.move_cursor_left(1).unwrap();

        ed.delete_until_inclusive(1).unwrap();
        assert_eq!(ed.cursor(), 1);
        assert_eq!(String::from(ed), "r");
    }

    #[test]
    fn test_cursor_when_init_buffer_is_not_empty() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::with_capacity(512);
        let buffer = Buffer::from("\u{1f469}\u{200d}\u{1f4bb} start here_".to_owned());
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new_with_init_buffer(
            &mut out,
            Prompt::from("prompt"),
            None,
            &mut history,
            &mut buf,
            buffer,
            &rules,
        )
        .unwrap();
        ed.insert_str_after_cursor("right").unwrap();
        assert_eq!(ed.cursor(), 18);
        assert_eq!(
            "\u{1f469}\u{200d}\u{1f4bb} start here_right",
            String::from(ed)
        );
    }

    fn new_editor<'a>(
        out: &'a mut Vec<u8>,
        history: &'a mut History,
        buf: &'a mut String,
        rules: &'a DefaultEditorRules<crate::DefaultWordDivideRule, crate::DefaultNewlineRule>,
    ) -> Editor<'a> {
        Editor::new(out, Prompt::from("$ "), None, history, buf, rules).unwrap()
    }

    /// The output after the last redraw (clear after cursor).
    fn last_redraw(out: &[u8]) -> String {
        let s = String::from_utf8_lossy(out).into_owned();
        match s.rfind("\x1B[J") {
            Some(i) => s[i..].to_string(),
            None => s,
        }
    }

    #[test]
    fn test_newline_hides_autosuggestion() {
        let mut out = Vec::new();
        let mut history = History::new();
        history.push("hello world").unwrap();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        {
            let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
            ed.insert_str_after_cursor("hello").unwrap();
            assert!(ed.is_currently_showing_autosuggestion());
            assert!(ed.handle_newline().unwrap());
            assert_eq!(String::from(ed), "hello");
        }
        let last = last_redraw(&out);
        assert!(!last.contains("world"), "{:?}", last);
        // The cursor is put after the text (no movement) and the line ended.
        assert!(
            last.ends_with("$ hello\r\x1B[7C\x1B[39m\x1B[49m\r\n"),
            "{:?}",
            last
        );
    }

    #[test]
    fn test_backslash_newline() {
        // Issue #21, after backslash enter the cursor is on the new line.
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        {
            let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
            ed.insert_str_after_cursor("echo \\").unwrap();
            assert!(!ed.handle_newline().unwrap());
            assert_eq!(ed.current_buffer().to_string(), "echo \\\n");
            assert_eq!(ed.cursor(), 7);
            // The inserted newline can be undone.
            ed.undo();
            assert_eq!(ed.current_buffer().to_string(), "echo \\");
        }
        let s = String::from_utf8_lossy(&out).into_owned();
        // The redraw after the newline: the empty second line is indented by
        // the prompt width and the cursor is put there.
        assert!(s.contains("$ echo \\\r\n\x1B[2C\r\x1B[2C"), "{:?}", s);
    }

    #[test]
    fn test_finish_line_with_completions() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["apple", "apricot", "banana"]);
        {
            let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
            ed.insert_str_after_cursor("a").unwrap();
            // Common prefix of "apple" and "apricot" ("banana" does not match).
            ed.complete(&mut completer).unwrap();
            assert_eq!(ed.current_buffer().to_string(), "ap");
            // The list opens with the first candidate highlighted; the buffer
            // is unchanged (the selection is independent of the text).
            ed.complete(&mut completer).unwrap();
            assert!(ed.completion_menu_open());
            assert_eq!(ed.current_buffer().to_string(), "ap");
            // Moving the highlight does not change the text.
            ed.move_completion(1).unwrap();
            assert_eq!(ed.current_buffer().to_string(), "ap");
            // Enter accepts the highlighted candidate ("apricot") and closes
            // the menu without finishing the line.
            assert!(!ed.handle_newline().unwrap());
            assert!(!ed.completion_menu_open());
            assert_eq!(ed.current_buffer().to_string(), "apricot");
            // The line is finished by a second Enter.
            ed.finish_line().unwrap();
        }
        let s = String::from_utf8_lossy(&out).into_owned();
        // The list was shown below the line.
        assert!(s.contains("apple") && s.contains("apricot"), "{:?}", s);
        // The accepted candidate is in the line.
        let last = last_redraw(&out);
        assert!(last.contains("apricot"), "{:?}", last);
    }

    #[test]
    fn test_single_completion() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["banana"]);
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.insert_str_after_cursor("eat ba").unwrap();
        ed.complete(&mut completer).unwrap();
        assert_eq!(ed.current_buffer().to_string(), "eat banana");
        // No completions.
        ed.insert_str_after_cursor(" x").unwrap();
        ed.complete(&mut completer).unwrap();
        assert_eq!(String::from(ed), "eat banana x");
    }

    #[test]
    fn test_single_completion_with_description_inserts() {
        // A single candidate inserts immediately, even with a description.
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        struct One;
        impl crate::Completer for One {
            fn completions(&mut self, start: &str) -> Vec<crate::Candidate> {
                if "banana".starts_with(start) {
                    vec![crate::Candidate::described("banana", "a yellow fruit")]
                } else {
                    vec![]
                }
            }
        }
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.insert_str_after_cursor("eat ba").unwrap();
        let mut c = One;
        ed.complete(&mut c).unwrap();
        assert_eq!(ed.current_buffer().to_string(), "eat banana");
        assert!(!ed.completion_menu_open());
    }

    #[test]
    fn test_completion_menu_move_wrap_accept() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["apple", "apricot", "avocado"]);
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.insert_str_after_cursor("a").unwrap();
        ed.complete(&mut completer).unwrap();
        assert!(ed.completion_menu_open());
        // Forward then backward wraps (0 -> 1 -> 2 -> 0 -> 2).
        ed.move_completion(1).unwrap();
        ed.move_completion(1).unwrap();
        ed.move_completion(1).unwrap();
        ed.move_completion(-1).unwrap();
        ed.accept_completion().unwrap();
        assert!(!ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "avocado");
    }

    #[test]
    fn test_completion_menu_close_without_inserting() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["apple", "apricot", "avocado"]);
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.insert_str_after_cursor("a").unwrap();
        ed.complete(&mut completer).unwrap();
        assert!(ed.completion_menu_open());
        ed.close_completion().unwrap();
        assert!(!ed.completion_menu_open());
        // The line is unchanged.
        assert_eq!(ed.current_buffer().to_string(), "a");
    }

    #[test]
    fn test_refilter_narrows_to_matching_candidates() {
        // refilter re-queries with the new word, so accepting takes a candidate
        // that matches the typed prefix (not one from the list before typing).
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["apple", "avocado"]);
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.insert_str_after_cursor("a").unwrap();
        ed.complete(&mut completer).unwrap(); // menu [apple, avocado], highlight apple
        assert!(ed.completion_menu_open());
        // Type "v": refilter narrows to [avocado]; accepting now takes avocado
        // (without the refilter the highlight still points at "apple").
        ed.insert_str_after_cursor("v").unwrap();
        ed.refilter_completion(&mut completer).unwrap();
        assert!(ed.completion_menu_open());
        ed.accept_completion().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "avocado");
    }

    #[test]
    fn test_refilter_back_to_empty_restores_the_start_menu() {
        // A menu opened on an empty word (Tab on an empty line): filtering then
        // backspacing back over everything returns to the full list, not closes.
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["apple", "avocado", "banana"]);
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.complete(&mut completer).unwrap(); // Tab on empty -> full list
        assert!(ed.completion_menu_open());
        // Filter down to a single candidate ("av" -> [avocado]).
        ed.insert_str_after_cursor("av").unwrap();
        ed.refilter_completion(&mut completer).unwrap();
        assert!(ed.completion_menu_open());
        // Backspace back over everything: the menu returns to the full list.
        ed.delete_before_cursor().unwrap();
        ed.refilter_completion(&mut completer).unwrap();
        ed.delete_before_cursor().unwrap();
        ed.refilter_completion(&mut completer).unwrap();
        assert!(ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "");
        // The restored list is the full one (first candidate "apple", not the
        // filtered "avocado").
        ed.accept_completion().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "apple");
    }

    #[test]
    fn test_refilter_back_over_a_word_closes_at_empty() {
        // A menu opened on a non-empty word: backspacing back over everything
        // (past the word to an empty buffer) closes the menu, after returning to
        // the menu it started with at the word.
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["apple", "avocado"]);
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.insert_str_after_cursor("a").unwrap();
        ed.complete(&mut completer).unwrap(); // menu [apple, avocado]
        ed.insert_str_after_cursor("v").unwrap();
        ed.refilter_completion(&mut completer).unwrap(); // [avocado]
        // Back to the word: the menu it started with.
        ed.delete_before_cursor().unwrap();
        ed.refilter_completion(&mut completer).unwrap();
        assert!(ed.completion_menu_open());
        // One more backspace (to empty) closes it.
        ed.delete_before_cursor().unwrap();
        ed.refilter_completion(&mut completer).unwrap();
        assert!(!ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "");
    }

    #[test]
    fn test_refilter_space_closes() {
        // Typing a space finishes the word and closes the menu, even when the
        // menu was opened on an empty word.
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["apple", "banana"]);
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.complete(&mut completer).unwrap(); // Tab on empty -> full list (home "")
        assert!(ed.completion_menu_open());
        ed.insert_str_after_cursor(" ").unwrap();
        ed.refilter_completion(&mut completer).unwrap();
        assert!(!ed.completion_menu_open());
    }

    #[test]
    fn test_refilter_updates_the_rendered_list() {
        // The redraw after refilter shows the filtered candidate and not the
        // one that no longer matches.
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["apple", "avocado"]);
        {
            let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
            ed.insert_str_after_cursor("a").unwrap();
            ed.complete(&mut completer).unwrap(); // menu [apple, avocado]
            ed.insert_str_after_cursor("v").unwrap();
            ed.refilter_completion(&mut completer).unwrap(); // -> [avocado]
        }
        let last = last_redraw(&out);
        assert!(last.contains("avocado"), "{:?}", last);
        assert!(!last.contains("apple"), "{:?}", last);
    }

    #[test]
    fn test_refilter_closes_on_no_match() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["apple", "avocado"]);
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.insert_str_after_cursor("a").unwrap();
        ed.complete(&mut completer).unwrap(); // menu [apple, avocado]
        assert!(ed.completion_menu_open());
        // A char that matches nothing closes the menu; the line keeps the input.
        ed.insert_str_after_cursor("z").unwrap();
        ed.refilter_completion(&mut completer).unwrap();
        assert!(!ed.completion_menu_open());
        assert_eq!(ed.current_buffer().to_string(), "az");
    }

    #[test]
    fn test_menu_complete_style_cycles() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut completer = crate::BasicCompleter::new(vec!["apple", "apricot"]);
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.set_menu_style(crate::MenuStyle::MenuComplete);
        ed.insert_str_after_cursor("a").unwrap();
        // Common prefix.
        ed.complete(&mut completer).unwrap();
        assert_eq!(ed.current_buffer().to_string(), "ap");
        // The menu opens (no highlight).
        ed.complete(&mut completer).unwrap();
        assert!(ed.completion_menu_open());
        // Cycling replaces the word with each candidate in turn, wrapping.
        ed.complete(&mut completer).unwrap();
        assert_eq!(ed.current_buffer().to_string(), "apple");
        ed.complete(&mut completer).unwrap();
        assert_eq!(ed.current_buffer().to_string(), "apricot");
        ed.complete(&mut completer).unwrap();
        assert_eq!(ed.current_buffer().to_string(), "apple");
    }

    #[test]
    fn test_history_navigation() {
        let mut out = Vec::new();
        let mut history = History::new();
        for h in ["one", "two", "three"] {
            history.push(h).unwrap();
        }
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.move_up().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "three");
        ed.move_up().unwrap();
        ed.move_up().unwrap();
        ed.move_up().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "one");
        assert_eq!(ed.current_history_location(), Some(0));
        // Editing history does not change it.
        ed.insert_str_after_cursor("!").unwrap();
        assert_eq!(ed.current_buffer().to_string(), "one!");
        ed.move_down().unwrap();
        ed.move_down().unwrap();
        ed.move_down().unwrap();
        assert_eq!(ed.current_history_location(), None);
        assert_eq!(ed.current_buffer().to_string(), "");
        ed.move_down().unwrap();
        assert_eq!(ed.current_history_location(), None);
        ed.move_to_start_of_history().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "one");
        ed.move_to_end_of_history().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "");
        // Prefix search.
        ed.insert_str_after_cursor("t").unwrap();
        ed.move_up().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "three");
        ed.move_up().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "two");
        ed.move_down().unwrap();
        ed.move_down().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "t");
        assert_eq!(String::from(ed), "t");
    }

    #[test]
    fn test_history_shrinks_on_reload() {
        // A reload of a shared history file that has fewer items must not
        // leave the editor pointing past the end of history.
        let mut tmp = std::env::temp_dir();
        tmp.push(format!("sl_liner_shrink_{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(&tmp, "one\ntwo\nthree\n").unwrap();
        let mut history = History::new();
        history.set_file_name_and_load_history(&tmp).unwrap();
        let mut out = Vec::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        {
            let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
            ed.move_up().unwrap();
            assert_eq!(ed.current_history_location(), Some(2));
            // Another process compacts the file.
            std::fs::write(&tmp, "one\n").unwrap();
            ed.history_fresh = false;
            ed.freshen_history();
            assert_eq!(ed.current_history_location(), None);
            ed.move_up().unwrap();
            assert_eq!(ed.current_buffer().to_string(), "one");
        }
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn test_search() {
        let mut out = Vec::new();
        let mut history = History::new();
        for h in ["cargo build", "ls", "cargo test"] {
            history.push(h).unwrap();
        }
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.search(false).unwrap();
        ed.insert_str_after_cursor("cargo").unwrap();
        assert!(ed.is_currently_showing_autosuggestion());
        // Newest match first, then older.
        ed.search(false).unwrap();
        ed.accept_autosuggestion().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "cargo build");
        // Enter during a search accepts the match.
        ed.current_buffer_mut().truncate(0);
        ed.move_cursor_to_start_of_line().unwrap();
        ed.search(false).unwrap();
        ed.insert_str_after_cursor("test").unwrap();
        assert!(ed.handle_newline().unwrap());
        assert_eq!(String::from(ed), "cargo test");
    }

    #[test]
    fn test_flip_case() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.insert_str_after_cursor("aB1\u{e9}").unwrap();
        ed.move_cursor_to_start_of_line().unwrap();
        for _ in 0..5 {
            ed.flip_case().unwrap();
        }
        assert_eq!(String::from(ed), "Ab1\u{c9}");
    }

    #[test]
    fn test_search_prompt_single_line() {
        // A search started on a multi-line buffer shows the newline escaped
        // (the prompt is one line).
        let mut out = Vec::new();
        let mut history = History::new();
        history.push("a\nb c").unwrap();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.insert_str_after_cursor("a\nb").unwrap();
        ed.search(false).unwrap();
        let prompt = ed.get_prompt();
        assert!(!prompt.contains('\n'), "{:?}", prompt);
        assert!(prompt.contains("a\\nb"), "{:?}", prompt);
    }

    #[test]
    fn test_history_navigation_keeps_register_and_undo() {
        let mut out = Vec::new();
        let mut history = History::new();
        history.push("one").unwrap();
        history.push("two").unwrap();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.move_up().unwrap();
        // Kill the entry then move to another one, the register is kept.
        ed.move_cursor_to_start_of_line().unwrap();
        ed.delete_all_after_cursor().unwrap();
        ed.move_up().unwrap();
        assert_eq!(ed.current_buffer().to_string(), "one");
        // Undo does not go back to the previous entry.
        assert_eq!(ed.undo(), None);
        assert_eq!(ed.current_buffer().to_string(), "one");
        // Paste the killed text.
        ed.current_buffer_mut()
            .insert_register_around_idx(3, 1, false);
        assert_eq!(ed.current_buffer().to_string(), "onetwo");
    }

    #[test]
    fn test_paste() {
        let mut out = Vec::new();
        let mut history = History::new();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
        ed.insert_str_after_cursor("x").unwrap();
        ed.move_cursor_to_start_of_line().unwrap();
        // Newlines and tabs are text, CR/CRLF are newlines, escapes and other
        // controls are dropped, trailing newlines too.
        ed.insert_pasted("a\tb\r\nc\rd\x1b\x07\u{e9}\n\n").unwrap();
        assert_eq!(ed.current_buffer().to_string(), "a\tb\nc\nd\u{e9}x");
        assert_eq!(ed.cursor(), 8);
        // One undo step.
        ed.undo();
        assert_eq!(ed.current_buffer().to_string(), "x");
        // Nothing left to paste.
        ed.insert_pasted("\n\x1b").unwrap();
        assert_eq!(ed.current_buffer().to_string(), "x");
    }

    #[test]
    fn test_finish_line_during_search() {
        // Aborting a search leaves the search prompt and the match shown (it
        // used to show the search term as if it was the line).
        let mut out = Vec::new();
        let mut history = History::new();
        history.push("cargo build").unwrap();
        let mut buf = String::new();
        let rules = DefaultEditorRules::default();
        {
            let mut ed = new_editor(&mut out, &mut history, &mut buf, &rules);
            ed.search(false).unwrap();
            ed.insert_str_after_cursor("bui").unwrap();
            ed.finish_line().unwrap();
            assert!(!ed.is_searching());
        }
        let s = String::from_utf8(out).unwrap();
        let last = s.rsplit("\x1B[J").next().unwrap();
        assert!(last.contains("(search)"), "{:?}", last);
        assert!(last.contains("cargo build"), "{:?}", last);
        assert!(last.ends_with("\r\n"), "{:?}", last);
    }
}
