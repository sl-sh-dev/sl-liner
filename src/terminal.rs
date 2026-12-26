use crate::context::ColorClosure;
use crate::prompt::Prompt;
use crate::{Buffer, Candidate, Cursor, ScreenLayout, util};
use sl_console::{clear, color, cursor};
use std::fmt::Write;
use std::io;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// A position on the terminal relative to the start of the prompt line, row 0
/// is the (last) prompt line.  col can be equal to the terminal width, that
/// means the terminal is in the "pending wrap" state (the last column was
/// written to) and the next char goes to the next row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pos {
    pub(crate) row: usize,
    pub(crate) col: usize,
}

/// Width of a grapheme for layout purposes.  A carriage return is not written
/// (see show_lines) so it has no width.
fn grapheme_width(g: &str) -> usize {
    util::text_width(g)
}

/// A tab is written as these spaces (a real tab would move the cursor to a
/// tab stop that depends on the column).
const TAB_SPACES: &str = "    ";
const _: () = assert!(TAB_SPACES.len() == util::TAB_WIDTH);

/// A line to write to the terminal, carriage returns would move the cursor to
/// the start of the row so they are removed and tabs are written as spaces.
fn printable_line(line: &str) -> std::borrow::Cow<'_, str> {
    if line.contains(['\r', '\t']) {
        std::borrow::Cow::Owned(line.replace('\r', "").replace('\t', TAB_SPACES))
    } else {
        std::borrow::Cow::Borrowed(line)
    }
}

/// Column a continuation line (line after a newline in the buffer) starts at,
/// they are indented by the prompt width (cursor::Right stops at the last
/// column).
fn continuation_col(prompt_width: usize, width: usize) -> usize {
    prompt_width.min(width.saturating_sub(1))
}

/// Where a grapheme of width gw starting at pos is drawn (it moves to the next
/// row if it does not fit on this one).
fn draw_pos(pos: Pos, gw: usize, width: usize) -> Pos {
    if pos.col + gw > width && pos.col > 0 {
        Pos {
            row: pos.row + 1,
            col: 0,
        }
    } else {
        pos
    }
}

/// Where grapheme g (not a newline) written at pos is drawn and the position
/// after it.
fn place(pos: Pos, g: &str, width: usize) -> (Pos, Pos) {
    if g == "\t" {
        // Written as spaces, they wrap one at a time.
        let start = draw_pos(pos, 1, width);
        let mut end = pos;
        for _ in 0..TAB_SPACES.len() {
            end = draw_pos(end, 1, width);
            end.col += 1;
        }
        (start, end)
    } else {
        let gw = grapheme_width(g);
        let start = draw_pos(pos, gw, width);
        (
            start,
            Pos {
                row: start.row,
                col: start.col + gw,
            },
        )
    }
}

/// Advance pos over line (which must not contain a newline).
fn advance(mut pos: Pos, line: &str, width: usize) -> Pos {
    for g in line.graphemes(true) {
        pos = place(pos, g, width).1;
    }
    pos
}

/// The position after a newline that follows pos.
fn after_newline(pos: Pos, prompt_width: usize, width: usize) -> Pos {
    Pos {
        row: pos.row + 1,
        col: continuation_col(prompt_width, width),
    }
}

/// Layout information for the prompt and buffer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Metrics {
    width: usize,
    prompt_width: usize,
    /// Where the terminal cursor is after writing the prompt and text (and
    /// resolving a pending wrap at the end).
    end: Pos,
    /// The text ends exactly at the right margin.
    end_pending_wrap: bool,
    /// Where the cursor needs to be.
    cursor: Pos,
    /// Where the (last line of the) prompt ends.
    prompt_end: Pos,
}

impl Metrics {
    /// Compute the layout of prompt followed by the text with the cursor before
    /// grapheme cursor_idx of text (clamped to the end of text).
    pub(crate) fn from_text(prompt: &str, text: &str, cursor_idx: usize, width: usize) -> Self {
        let width = width.max(1);
        let prompt_width = util::last_prompt_line_width(prompt);
        // Lay the prompt out like text, a wide char that does not fit at the
        // end of a row wraps early.
        let prompt_end = advance(
            Pos::default(),
            &util::remove_codes(util::handle_prompt(prompt)),
            width,
        );
        let mut pos = prompt_end;
        let mut cursor = None;
        for (i, g) in text.graphemes(true).enumerate() {
            if g == "\n" || g == "\r\n" {
                if i == cursor_idx {
                    // The cursor can not be past the last column.
                    cursor = Some(Pos {
                        row: pos.row,
                        col: pos.col.min(width - 1),
                    });
                }
                pos = after_newline(pos, prompt_width, width);
            } else {
                let (start, end) = place(pos, g, width);
                pos = start;
                if i == cursor_idx {
                    // At the right margin (before a zero width grapheme) the
                    // cursor shows where the next char goes.
                    cursor = Some(if pos.col >= width {
                        Pos {
                            row: pos.row + 1,
                            col: 0,
                        }
                    } else {
                        pos
                    });
                }
                pos = end;
            }
        }
        let end_pending_wrap = pos.col >= width;
        if end_pending_wrap {
            pos = Pos {
                row: pos.row + 1,
                col: 0,
            };
        }
        Metrics {
            width,
            prompt_width,
            end: pos,
            end_pending_wrap,
            cursor: cursor.unwrap_or(pos),
            prompt_end,
        }
    }

    /// Metrics for the buffer (or the autosuggestion that is displayed instead).
    pub(crate) fn new(
        prompt: &str,
        buf: &Buffer,
        cursor: &Cursor,
        autosuggestion: Option<&Buffer>,
    ) -> io::Result<Self> {
        let width = util::terminal_width()?;
        let text = autosuggestion.unwrap_or(buf);
        Ok(Self::from_text(
            prompt,
            text.range_graphemes_all().slice(),
            cursor.curr_grapheme(),
            width,
        ))
    }

    /// Number of terminal rows the prompt and text use.
    pub(crate) fn num_rows(&self) -> usize {
        self.end.row + 1
    }

    #[cfg(test)]
    pub(crate) fn cursor_rc(&self) -> (usize, usize) {
        (self.cursor.row, self.cursor.col)
    }
}

/// An interface to simplify writing to and clearing the terminal. This is where most
/// of the display logic for interfacing with the console library exists.
pub struct Terminal<'a> {
    out: &'a mut dyn io::Write,
    // The line of the cursor relative to the prompt. 1-indexed.
    // So if the cursor is on the same line as the prompt, `term_cursor_line == 1`.
    // If the cursor is on the line below the prompt, `term_cursor_line == 2`.
    term_cursor_line: usize,
    // Last text that was colorized and its colorized lines.
    color_lines: Option<(String, Vec<String>)>,
    // A closure that is evaluated just before we write to out.
    // This allows us to do custom syntax highlighting and other fun stuff.
    closure: Option<ColorClosure>,
    // Use the closure if it is set.
    use_closure: bool,
    buf: &'a mut String,
    // Where the prompt starts in buf.
    text_start: usize,
    // What the last display left on the screen (only reported, the display does
    // not use it).
    layout: ScreenLayout,
    // Rows of the screen for the prompt and text, if they need more only the
    // rows around the cursor are shown (None to show everything).
    max_rows: Option<usize>,
    // The lines of a multi-line prompt before its last line (written once,
    // again after clearing the screen), each ending with \r\n.
    prompt_head: String,
}

/// Writes the rows top..top + rows of the layout of a stream written by
/// write_prompt/show_lines (the rest is clipped).  Escape sequences (colors)
/// are all written, text only if it is in the window.  Keeps track of where
/// the terminal cursor is (row relative to the window).
struct Clip {
    out: String,
    width: usize,
    top: usize,
    rows: usize,
    /// Position in the layout of the stream.
    pos: Pos,
    /// Terminal cursor, row relative to top.
    term: Pos,
}

impl Clip {
    fn new(width: usize, top: usize, rows: usize) -> Self {
        Clip {
            out: String::new(),
            width,
            top,
            rows,
            pos: Pos::default(),
            term: Pos::default(),
        }
    }

    /// Move the terminal cursor to target (row relative to top).
    fn move_to(&mut self, target: Pos) {
        if self.term.col >= self.width {
            // Pending wrap, resolve it (see show_lines).
            self.out.push_str(" \r");
            self.term = Pos {
                row: self.term.row + 1,
                col: 0,
            };
        }
        if target.row > self.term.row {
            for _ in self.term.row..target.row {
                self.out.push_str("\r\n");
            }
            self.term = Pos {
                row: target.row,
                col: 0,
            };
        } else if target.row < self.term.row {
            let _ = write!(
                self.out,
                "{}",
                cursor::Up(to_u16(self.term.row - target.row))
            );
            self.term.row = target.row;
        }
        if self.term.col != target.col {
            self.out.push('\r');
            if target.col > 0 {
                let _ = write!(self.out, "{}", cursor::Right(to_u16(target.col)));
            }
            self.term.col = target.col;
        }
    }

    /// Text grapheme g.
    fn text(&mut self, g: &str) {
        let gw = grapheme_width(g);
        let at = if gw > 0 {
            draw_pos(self.pos, gw, self.width)
        } else {
            self.pos
        };
        if at.row >= self.top && at.row < self.top + self.rows {
            let target = Pos {
                row: at.row - self.top,
                col: at.col,
            };
            // Where the terminal would draw it from where it is.
            let natural = if gw > 0 {
                draw_pos(self.term, gw, self.width)
            } else {
                self.term
            };
            if natural != target {
                self.move_to(target);
            }
            self.out.push_str(g);
            self.term = Pos {
                row: target.row,
                col: target.col + gw,
            };
        }
        self.pos = Pos {
            row: at.row,
            col: at.col + gw,
        };
    }

    fn feed(&mut self, stream: &str) {
        let mut rest = stream;
        while let Some(c) = rest.chars().next() {
            if c == '\x1B' {
                let len = util::escape_len(rest);
                let esc = &rest[..len];
                if let Some(n) = esc.strip_prefix("\x1B[").and_then(|e| e.strip_suffix('C')) {
                    // Cursor right, positions are handled by move_to.
                    let n: usize = n.parse().unwrap_or(1).max(1);
                    self.pos.col = (self.pos.col + n).min(self.width.saturating_sub(1));
                } else {
                    self.out.push_str(esc);
                }
                rest = &rest[len..];
            } else if c == '\r' {
                self.pos.col = 0;
                rest = &rest[1..];
            } else if c == '\n' {
                self.pos.row += 1;
                rest = &rest[1..];
            } else if c.is_control() {
                // Zero width (readline markers), pass it on.
                self.out.push(c);
                rest = &rest[c.len_utf8()..];
            } else {
                let end = rest.find(|c: char| c.is_control()).unwrap_or(rest.len());
                for g in rest[..end].graphemes(true) {
                    self.text(g);
                }
                rest = &rest[end..];
            }
        }
    }
}

fn fmt_io_err(err: std::fmt::Error) -> io::Error {
    io::Error::other(err.to_string())
}

/// Clamp a count to what a cursor movement escape takes.
fn to_u16(n: usize) -> u16 {
    n.min(u16::MAX as usize) as u16
}

/// Marks a truncated completion (ASCII, … is two columns wide on some
/// terminals).
const TRUNCATED: char = '>';

/// A completion as displayed, control chars (a newline in a file name for
/// instance) are shown as '?'.
fn displayed_completion(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains(char::is_control) {
        std::borrow::Cow::Owned(
            s.chars()
                .map(|c| if c.is_control() { '?' } else { c })
                .collect(),
        )
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

/// Truncate s to at most max_width columns, ending with TRUNCATED if
/// truncated.
fn truncate_to_width(s: &str, max_width: usize) -> String {
    if s.width() <= max_width {
        return s.to_string();
    }
    let mut res = String::new();
    let mut w = 0;
    for g in s.graphemes(true) {
        let gw = grapheme_width(g);
        if w + gw + 1 > max_width {
            break;
        }
        res.push_str(g);
        w += gw;
    }
    if max_width > 0 {
        res.push(TRUNCATED);
    }
    res
}

impl<'a> Terminal<'a> {
    pub fn new(
        closure: Option<ColorClosure>,
        buf: &'a mut String,
        out: &'a mut dyn io::Write,
    ) -> Self {
        Terminal {
            out,
            term_cursor_line: 1,
            layout: ScreenLayout::default(),
            color_lines: None,
            closure,
            buf,
            use_closure: true,
            text_start: 0,
            max_rows: None,
            prompt_head: String::new(),
        }
    }

    pub fn make_prompt(&mut self, prompt: Prompt) -> io::Result<Prompt> {
        // If the previous output did not end with a newline the ⏎ will be
        // left at its end and the prompt starts on the next line, otherwise
        // the ⏎ and padding wrap back to an empty line which is cleared.
        self.out.write_all("⏎".as_bytes())?;
        let width = util::terminal_width().unwrap_or(80);
        let padding = " ".repeat(width.saturating_sub(1));
        self.out.write_all(padding.as_bytes())?;
        self.out.write_all("\r \r".as_bytes())?; // Erase the "⏎" if nothing overwrites it
        let Prompt {
            prefix,
            mut prompt,
            suffix,
        } = prompt;
        for (i, pline) in prompt.split('\n').enumerate() {
            if i > 0 {
                self.out.write_all(b"\r\n")?;
            }
            self.out.write_all(pline.as_bytes())?;
        }
        if let Some(index) = prompt.rfind('\n') {
            let (head, last) = prompt.split_at(index + 1);
            self.prompt_head = head.replace('\n', "\r\n");
            prompt = last.into()
        }
        Ok(Prompt {
            prefix,
            prompt,
            suffix,
        })
    }

    pub fn set_closure(&mut self, closure: ColorClosure) -> &mut Self {
        self.closure = Some(closure);
        self
    }

    pub fn use_closure(&mut self, use_closure: bool) {
        self.use_closure = use_closure;
    }

    /// Is the color closure used (or the colors it gave last)?
    pub(crate) fn is_using_closure(&self) -> bool {
        self.use_closure
    }

    /// The lines of text colorized by the closure.  It is called once with all
    /// of the text so it sees all the lines (an open string or paren on a
    /// previous line), if it does not keep the lines it is called for each
    /// line.  If the closure is not used now (while typing) the start of each
    /// line that did not change keeps its last colors.
    fn colorize_lines(&mut self, text: &str) -> Vec<String> {
        let plain: Vec<&str> = text.split('\n').collect();
        match self.closure {
            Some(ref mut f) if self.use_closure => {
                let colored = f(text);
                let mut lines: Vec<String> = colored.split('\n').map(str::to_string).collect();
                if lines.len() != plain.len() {
                    lines = plain.iter().map(|l| f(l)).collect();
                }
                self.color_lines = Some((text.to_string(), lines.clone()));
                lines
            }
            Some(_) => {
                let old = self
                    .color_lines
                    .as_ref()
                    .map(|(t, c)| (t.split('\n').collect::<Vec<_>>(), c));
                plain
                    .iter()
                    .enumerate()
                    .map(|(i, line)| {
                        if let Some((old_plain, old_colored)) = &old
                            && let (Some(op), Some(oc)) = (old_plain.get(i), old_colored.get(i))
                            && let Some(rest) = line.strip_prefix(op)
                        {
                            format!("{oc}{rest}")
                        } else {
                            line.to_string()
                        }
                    })
                    .collect()
            }
            None => plain.iter().map(|l| l.to_string()).collect(),
        }
    }

    /// Write line where the first buf_bytes bytes are from the buffer (shown as
    /// colored) and the rest from the autosuggestion.
    fn display_with_suggest(
        &mut self,
        line: &str,
        mut buf_bytes: usize,
        colored: &str,
    ) -> io::Result<()> {
        while !line.is_char_boundary(buf_bytes) {
            buf_bytes -= 1;
        }
        self.buf.push_str(colored);
        write!(self.buf, "{}", color::Yellow.fg_str()).map_err(fmt_io_err)?;
        self.buf.push_str(&printable_line(&line[buf_bytes..]));
        Ok(())
    }

    pub fn clear(&mut self) -> io::Result<()> {
        write!(self.buf, "{}{}", clear::All, cursor::Goto(1, 1)).map_err(fmt_io_err)?;
        // the lines of the prompt before the one that is redrawn
        self.buf.push_str(&self.prompt_head);
        self.term_cursor_line = 1;
        Ok(())
    }

    /// Rows of the screen the prompt and text can use, if they need more the
    /// rows around the cursor are shown.  None shows all of them.
    pub(crate) fn set_max_rows(&mut self, max_rows: Option<usize>) {
        self.max_rows = max_rows;
    }

    pub fn write_prompt(&mut self, prompt: &str) -> io::Result<()> {
        self.text_start = self.buf.len();
        // Tabs are spaces like in the buffer (the layout counts them so).
        self.buf.push_str(&prompt.replace('\t', TAB_SPACES));
        Ok(())
    }

    /// Write the completion list into output_buf, using at most max_rows rows
    /// of a terminal width columns wide.  Returns the number of rows written
    /// (the last row is not terminated with a newline).
    ///
    /// Rows never use the last column (so the terminal does not wrap) and if
    /// there are more rows than fit the rows around the highlighted completion
    /// are shown followed by a status row.
    fn print_completion_list(
        completions: &[Candidate],
        highlighted: Option<usize>,
        output_buf: &mut String,
        width: usize,
        max_rows: usize,
    ) -> io::Result<usize> {
        if completions.is_empty() {
            return Ok(0);
        }
        // A description or an icon needs the single-column layout: a
        // description column does not fit between the packed grid columns.
        if completions
            .iter()
            .any(|c| c.desc.is_some() || c.icon.is_some())
        {
            return Self::print_completion_list_detailed(
                completions,
                highlighted,
                output_buf,
                width,
                max_rows,
            );
        }
        // Never write to the last column.
        let avail = width.saturating_sub(1).max(1);
        let completions: Vec<_> = completions
            .iter()
            .map(|c| displayed_completion(&c.text))
            .collect();
        let max_word_width = completions.iter().map(|c| c.width()).max().unwrap_or(0);
        // Two spaces between columns (not after the last one).
        let col_width = max_word_width + 2;
        let cols = ((avail + 2) / col_width).max(1);
        let total_rows = completions.len().div_ceil(cols);
        let max_rows = max_rows.max(1);

        let (first_row, num_rows, status) = if total_rows <= max_rows {
            (0, total_rows, false)
        } else {
            // Reserve a row for the status line (if there is room for it).
            let status = max_rows > 1;
            let page_rows = if status { max_rows - 1 } else { 1 };
            let highlighted_row = highlighted.map_or(0, |i| i / cols);
            let first_row = (highlighted_row / page_rows) * page_rows;
            (first_row, page_rows.min(total_rows - first_row), status)
        };

        let mut rows_written = 0;
        for row in first_row..first_row + num_rows {
            if rows_written > 0 {
                output_buf.push_str("\r\n");
            }
            for col in 0..cols {
                let index = row * cols + col;
                let Some(com) = completions.get(index) else {
                    break;
                };
                let last_col = col + 1 == cols || index + 1 == completions.len();
                // The last column gets whatever is left of the row.
                let max_width = if last_col {
                    avail - col * col_width
                } else {
                    max_word_width
                };
                let text = truncate_to_width(com, max_width);
                let highlight = Some(index) == highlighted;
                if highlight {
                    write!(
                        output_buf,
                        "{}{}",
                        color::Black.fg_str(),
                        color::White.bg_str()
                    )
                    .map_err(fmt_io_err)?;
                }
                output_buf.push_str(&text);
                if highlight {
                    write!(
                        output_buf,
                        "{}{}",
                        color::Reset.bg_str(),
                        color::Reset.fg_str()
                    )
                    .map_err(fmt_io_err)?;
                }
                if !last_col {
                    output_buf.push_str(&" ".repeat(col_width - text.width()));
                }
            }
            rows_written += 1;
        }
        if status {
            let first = first_row * cols + 1;
            let last = ((first_row + num_rows) * cols).min(completions.len());
            let line = format!("[{}-{} of {}]", first, last, completions.len());
            output_buf.push_str("\r\n");
            output_buf.push_str(&truncate_to_width(&line, avail));
            rows_written += 1;
        }

        Ok(rows_written)
    }

    /// A single-column list with a description column, used when a candidate
    /// carries a description or an icon (the packed grid has no room for a
    /// column).  Each row is the text (with its icon) padded to the widest,
    /// then the description left-aligned in its own column; the highlighted row
    /// is rendered in reverse video.  When there are more candidates than fit,
    /// a page around the highlighted one is shown followed by a
    /// `[first-last of total]` marker.
    fn print_completion_list_detailed(
        completions: &[Candidate],
        highlighted: Option<usize>,
        output_buf: &mut String,
        width: usize,
        max_rows: usize,
    ) -> io::Result<usize> {
        if completions.is_empty() {
            return Ok(0);
        }
        // Never write to the last column.
        let avail = width.saturating_sub(1).max(1);

        // The description column starts after the widest text (plus its icon)
        // and a gap; only show it when there is room and some candidate has one.
        let gap = 2;
        let max_text_width = completions
            .iter()
            .map(|c| {
                c.icon.as_ref().map_or(0, |i| i.width()) + displayed_completion(&c.text).width()
            })
            .max()
            .unwrap_or(0);
        let desc_start = max_text_width + gap;
        let desc_avail = avail.saturating_sub(desc_start);
        let show_desc = desc_avail >= 1 && completions.iter().any(|c| c.desc.is_some());

        // Window around the highlighted candidate, reserving a row for the status.
        let total = completions.len();
        let max_rows = max_rows.max(1);
        let (first_row, num_rows, status) = if total <= max_rows {
            (0, total, false)
        } else {
            let status = max_rows > 1;
            let page_rows = if status { max_rows - 1 } else { 1 };
            let highlighted_row = highlighted.unwrap_or(0);
            let first_row = (highlighted_row / page_rows) * page_rows;
            (first_row, page_rows.min(total - first_row), status)
        };

        let mut rows_written = 0;
        for (index, c) in completions
            .iter()
            .enumerate()
            .skip(first_row)
            .take(num_rows)
        {
            if rows_written > 0 {
                output_buf.push_str("\r\n");
            }
            let highlight = Some(index) == highlighted;
            if highlight {
                write!(
                    output_buf,
                    "{}{}",
                    color::Black.fg_str(),
                    color::White.bg_str()
                )
                .map_err(fmt_io_err)?;
            }
            // The text (with its icon), truncated to the room it has.
            let text_room = if show_desc { max_text_width } else { avail };
            let mut row = String::new();
            if let Some(icon) = &c.icon {
                row.push_str(icon);
            }
            row.push_str(&displayed_completion(&c.text));
            let row = truncate_to_width(&row, text_room);
            output_buf.push_str(&row);
            if show_desc && let Some(desc) = &c.desc {
                let pad = desc_start.saturating_sub(util::text_width(&row));
                output_buf.push_str(&" ".repeat(pad));
                output_buf.push_str(&truncate_to_width(desc, desc_avail));
            }
            if highlight {
                write!(
                    output_buf,
                    "{}{}",
                    color::Reset.bg_str(),
                    color::Reset.fg_str()
                )
                .map_err(fmt_io_err)?;
            }
            rows_written += 1;
        }
        if status {
            let first = first_row + 1;
            let last = (first_row + num_rows).min(total);
            let line = format!("[{}-{} of {}]", first, last, total);
            output_buf.push_str("\r\n");
            output_buf.push_str(&truncate_to_width(&line, avail));
            rows_written += 1;
        }

        Ok(rows_written)
    }

    /// What is on the screen now.
    pub(crate) fn layout(&self) -> ScreenLayout {
        self.layout
    }

    /// The line is done, what was shown is not the editor's anymore.
    pub(crate) fn release_display(&mut self) {
        self.layout = ScreenLayout::default();
    }

    /// Erase what is shown (if anything) and leave the terminal cursor at the
    /// start of its first row, the next display starts there.
    pub(crate) fn erase(&mut self) -> io::Result<()> {
        if self.layout.rows == 0 {
            return Ok(());
        }
        self.clear_after_cursor()?;
        self.out.write_all(self.buf.as_bytes())?;
        self.buf.clear();
        self.term_cursor_line = 1;
        self.layout = ScreenLayout::default();
        self.out.flush()
    }

    pub fn clear_after_cursor(&mut self) -> io::Result<()> {
        // Turn off mouse reporting and application cursor key mode.
        self.buf.push_str("\x1B[?1000l\x1B[?1l");

        if self.term_cursor_line > 1 {
            write!(
                self.buf,
                "{}",
                cursor::Up(to_u16(self.term_cursor_line - 1))
            )
            .map_err(fmt_io_err)?;
        }

        write!(self.buf, "\r{}", clear::AfterCursor).map_err(fmt_io_err)
    }

    /// If showing completions write them, uses at most max_rows rows.  Returns
    /// the number of rows used.
    pub fn maybe_write_completions(
        &mut self,
        show_completions_hint: Option<&(Vec<Candidate>, Option<usize>)>,
        max_rows: usize,
    ) -> io::Result<usize> {
        // If we're cycling through completions, show those
        let mut completion_lines = 0;
        if let Some((completions, i)) = show_completions_hint
            && max_rows > 0
        {
            let width = util::terminal_width()?;
            completion_lines =
                Self::print_completion_list(completions, *i, self.buf, width, max_rows)?;
            if completion_lines > 0 {
                self.buf.push_str("\r\n");
            }
        }
        Ok(completion_lines)
    }

    /// Write the buffer (or the autosuggestion) after the prompt.
    pub(crate) fn show_lines(
        &mut self,
        buf: &Buffer,
        autosuggestion: Option<&Buffer>,
        metrics: Metrics,
        is_search: bool,
    ) -> io::Result<()> {
        // If we have an autosuggestion, we make the autosuggestion the buffer we print out.
        // We get the number of bytes in the buffer (but NOT the autosuggestion).
        // Then, we loop and subtract from that number until it's 0, in which case we are printing
        // the autosuggestion from here on (in a different color).
        let lines = match autosuggestion {
            Some(suggestion) => suggestion.lines(),
            None => buf.lines(),
        };
        let mut buf_num_remaining_bytes = buf.num_bytes();
        // Lines after the buffer are all autosuggestion.
        let suggestion_after_buf = autosuggestion.is_some() && !buf.is_empty();
        let width = metrics.width;
        let mut pos = metrics.prompt_end;
        // The buffer lines as written.
        let colored = if (is_search && autosuggestion.is_some()) || buf.is_empty() {
            Vec::new()
        } else {
            self.colorize_lines(&printable_line(&buf.to_string()))
        };
        let colored_line = |i: usize, line: &str| {
            colored
                .get(i)
                .cloned()
                .unwrap_or_else(|| printable_line(line).into_owned())
        };

        for (i, line) in lines.enumerate() {
            if i > 0 {
                // A line that ended in the last column leaves the terminal in
                // the pending wrap state, a space then CR moves to the start of
                // the next row on terminals with or without the deferred wrap.
                if pos.col >= width {
                    self.buf.push_str(" \r");
                } else {
                    self.buf.push_str("\r\n");
                }
                pos = after_newline(pos, metrics.prompt_width, width);
                if pos.col > 0 {
                    write!(self.buf, "{}", cursor::Right(to_u16(pos.col))).map_err(fmt_io_err)?;
                }
            }
            pos = advance(pos, line, width);

            if is_search && autosuggestion.is_some() {
                // The search match is all highlighted.
                write!(self.buf, "{}", color::Yellow.fg_str()).map_err(fmt_io_err)?;
                self.buf.push_str(&printable_line(line));
            } else if buf_num_remaining_bytes == 0 {
                if suggestion_after_buf {
                    write!(self.buf, "{}", color::Yellow.fg_str()).map_err(fmt_io_err)?;
                }
                self.buf.push_str(&printable_line(line));
            } else if line.len() > buf_num_remaining_bytes {
                let start = colored_line(i, line.get(..buf_num_remaining_bytes).unwrap_or(""));
                self.display_with_suggest(line, buf_num_remaining_bytes, &start)?;
                buf_num_remaining_bytes = 0;
            } else {
                // Count the newline as well.
                buf_num_remaining_bytes = buf_num_remaining_bytes.saturating_sub(line.len() + 1);
                let written_line = colored_line(i, line);
                self.buf.push_str(&written_line);
            }
        }
        Ok(())
    }

    /// Finish the display, put the terminal cursor at the editor's cursor and
    /// write everything out.
    pub(crate) fn display(&mut self, metrics: Metrics, completion_lines: usize) -> io::Result<()> {
        let total_rows = metrics.num_rows();
        match self.max_rows {
            Some(max_rows) if total_rows > max_rows => {
                // Taller than the screen (cursor::Up stops at the top), show
                // the rows around the cursor.  One row less than fits, the
                // cursor may need a row after the last one.
                let rows = max_rows.saturating_sub(1).max(1);
                let top = metrics
                    .cursor
                    .row
                    .saturating_sub(rows - 1)
                    .min(total_rows - rows);
                let stream = self.buf.split_off(self.text_start.min(self.buf.len()));
                let mut clip = Clip::new(metrics.width, top, rows);
                clip.feed(&stream);
                clip.move_to(Pos {
                    row: metrics.cursor.row - top,
                    col: metrics.cursor.col,
                });
                self.buf.push_str(&clip.out);
                self.term_cursor_line = completion_lines + metrics.cursor.row - top + 1;
                self.layout.rows = completion_lines + rows;
            }
            _ => {
                // At the end of the last column, move to the next row (see
                // show_lines).
                if metrics.end_pending_wrap {
                    self.buf.push_str(" \r");
                }

                // The term cursor is now on the bottom row. We may need to
                // move it up to the row where the true cursor is.
                let up = metrics.end.row.saturating_sub(metrics.cursor.row);
                if up > 0 {
                    write!(self.buf, "{}", cursor::Up(to_u16(up))).map_err(fmt_io_err)?;
                }
                self.buf.push('\r');
                if metrics.cursor.col > 0 {
                    write!(self.buf, "{}", cursor::Right(to_u16(metrics.cursor.col)))
                        .map_err(fmt_io_err)?;
                }

                self.term_cursor_line = completion_lines + metrics.cursor.row + 1;
                self.layout.rows = completion_lines + total_rows;
            }
        }
        self.layout.cursor_row = self.term_cursor_line - 1;
        self.layout.cursor_col = metrics.cursor.col;

        write!(
            self.buf,
            "{}{}",
            color::Reset.fg_str(),
            color::Reset.bg_str()
        )
        .map_err(fmt_io_err)?;

        self.out.write_all(self.buf.as_bytes())?;
        self.buf.clear();
        self.out.flush()?;

        Ok(())
    }

    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    pub fn write_newline(&mut self) -> io::Result<()> {
        self.out.write_all(b"\r\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DefaultEditorRules;

    fn pos(row: usize, col: usize) -> Pos {
        Pos { row, col }
    }

    #[test]
    fn test_metrics_cursor_beg_no_autosuggestion() {
        let rules = DefaultEditorRules::default();
        let cur = Cursor::new_with_divider(&rules);

        let buf = Buffer::from("hello hello".to_owned());
        let m = Metrics::new("&>", &buf, &cur, None).unwrap();
        assert_eq!(m.width, 80);
        assert_eq!(m.prompt_width, 2);
        assert_eq!(m.end, pos(0, 13));
        assert_eq!(m.cursor, pos(0, 2));
        assert_eq!(m.num_rows(), 1);
    }

    #[test]
    fn test_metrics_cursor_end_no_autosuggestion() {
        let rules = DefaultEditorRules::default();
        let mut cur = Cursor::new_with_divider(&rules);
        let buf = Buffer::from("hello hello".to_owned());
        cur.move_cursor_to_end_of_line(&buf);
        let m = Metrics::new("&>", &buf, &cur, None).unwrap();
        assert_eq!(m.end, pos(0, 13));
        assert_eq!(m.cursor, pos(0, 13));
    }

    #[test]
    fn test_metrics_cursor_beg_with_autosuggestion() {
        let rules = DefaultEditorRules::default();
        let cur = Cursor::new_with_divider(&rules);
        let buf = Buffer::from("hello hello".to_owned());
        let autosuggestion = Buffer::from("hello hello hello".to_owned());
        let m = Metrics::new("&>", &buf, &cur, Some(&autosuggestion)).unwrap();
        assert_eq!(m.end, pos(0, 19));
        assert_eq!(m.cursor, pos(0, 2));
    }

    #[test]
    fn test_metrics_cursor_end_with_autosuggestion() {
        let rules = DefaultEditorRules::default();
        let mut cur = Cursor::new_with_divider(&rules);
        let buf = Buffer::from("hello hello".to_owned());
        cur.move_cursor_to_end_of_line(&buf);
        let autosuggestion = Buffer::from("hello hello hello".to_owned());
        let m = Metrics::new("&>", &buf, &cur, Some(&autosuggestion)).unwrap();
        assert_eq!(m.end, pos(0, 19));
        assert_eq!(m.cursor, pos(0, 13));
    }

    #[test]
    fn test_metrics_cursor_multiline() {
        let rules = DefaultEditorRules::default();
        let mut cur = Cursor::new_with_divider(&rules);
        let buf = Buffer::from("hello hello\n".repeat(12));
        cur.move_cursor_to_end_of_line(&buf);
        let m = Metrics::new("&>", &buf, &cur, None).unwrap();
        // 12 lines plus the empty line after the last newline (indented by the
        // prompt width).
        assert_eq!(m.end, pos(12, 2));
        assert_eq!(m.cursor, pos(12, 2));
        assert_eq!(m.num_rows(), 13);
    }

    #[test]
    fn test_metrics_trailing_newline_cursor_on_new_line() {
        // Issue #21, after a backslash newline the cursor is on the new line.
        let m = Metrics::from_text("$ ", "echo \\\n", 7, 80);
        assert_eq!(m.cursor, pos(1, 2));
        assert_eq!(m.end, pos(1, 2));
        // Cursor before the newline.
        let m = Metrics::from_text("$ ", "echo \\\n", 6, 80);
        assert_eq!(m.cursor, pos(0, 8));
    }

    #[test]
    fn test_metrics_wrapping() {
        // Exactly fills a row: pending wrap, the cursor goes to the next row.
        let text = "a".repeat(8);
        let m = Metrics::from_text("$ ", &text, 8, 10);
        assert!(m.end_pending_wrap);
        assert_eq!(m.end, pos(1, 0));
        assert_eq!(m.cursor, pos(1, 0));
        // One more char.
        let text = "a".repeat(9);
        let m = Metrics::from_text("$ ", &text, 9, 10);
        assert!(!m.end_pending_wrap);
        assert_eq!(m.end, pos(1, 1));
        assert_eq!(m.cursor, pos(1, 1));
        let m = Metrics::from_text("$ ", &text, 3, 10);
        assert_eq!(m.cursor, pos(0, 5));
        let m = Metrics::from_text("$ ", &text, 8, 10);
        assert_eq!(m.cursor, pos(1, 0));
        // Empty prompt and buffer, no pending wrap (used to move a row down).
        let m = Metrics::from_text("", "", 0, 10);
        assert!(!m.end_pending_wrap);
        assert_eq!(m.end, pos(0, 0));
        // Empty line after a newline is not a pending wrap.
        let m = Metrics::from_text("", "abc\n", 4, 10);
        assert!(!m.end_pending_wrap);
        assert_eq!(m.end, pos(1, 0));
    }

    #[test]
    fn test_metrics_wide_chars() {
        // A wide char that does not fit in the last column wraps early.
        let text = format!("{}\u{1f980}", "a".repeat(7));
        let m = Metrics::from_text("$ ", &text, 8, 10);
        assert_eq!(m.end, pos(1, 2));
        assert_eq!(m.cursor, pos(1, 2));
        let m = Metrics::from_text("$ ", &text, 7, 10);
        assert_eq!(m.cursor, pos(1, 0));
        // Wide chars in the prompt.
        let m = Metrics::from_text("\u{1f980} ", "ab", 2, 80);
        assert_eq!(m.cursor, pos(0, 5));
    }

    #[test]
    fn test_metrics_full_line_then_newline() {
        // A line exactly filling the row followed by a newline does not use an
        // extra row.
        let text = format!("{}\nb", "a".repeat(8));
        let m = Metrics::from_text("$ ", &text, 10, 10);
        assert_eq!(m.end, pos(1, 3));
        // Cursor right before the newline is shown in the last column.
        let m = Metrics::from_text("$ ", &text, 8, 10);
        assert_eq!(m.cursor, pos(0, 9));
    }

    #[test]
    fn test_metrics_long_prompt() {
        let m = Metrics::from_text(&"p".repeat(10), "ab", 0, 10);
        assert_eq!(m.cursor, pos(1, 0));
        assert_eq!(m.end, pos(1, 2));
        let m = Metrics::from_text(&"p".repeat(12), "", 0, 10);
        assert_eq!(m.end, pos(1, 2));
    }

    #[test]
    fn test_last_arg_is_newline() {
        let newline = Buffer::from("\n".to_owned());
        assert!(newline.is_last_arg_newline());
        let carriage_return = Buffer::from("\n\r".to_owned());
        assert!(carriage_return.is_last_arg_newline());
    }

    fn completion_list(
        completions: &[&str],
        highlighted: Option<usize>,
        width: usize,
        max_rows: usize,
    ) -> (usize, String) {
        let completions: Vec<Candidate> = completions.iter().map(|s| Candidate::new(*s)).collect();
        let mut out = String::new();
        let rows =
            Terminal::print_completion_list(&completions, highlighted, &mut out, width, max_rows)
                .unwrap();
        (rows, out)
    }

    /// The same, for candidates that carry a description (the detailed
    /// single-column layout).
    fn completion_list_desc(
        completions: &[(&str, &str)],
        highlighted: Option<usize>,
        width: usize,
        max_rows: usize,
    ) -> (usize, String) {
        let completions: Vec<Candidate> = completions
            .iter()
            .map(|(text, desc)| Candidate::described(*text, *desc))
            .collect();
        let mut out = String::new();
        let rows =
            Terminal::print_completion_list(&completions, highlighted, &mut out, width, max_rows)
                .unwrap();
        (rows, out)
    }

    /// Check rows matches the output and that no row reaches the last column.
    fn check_rows(rows: usize, out: &str, width: usize) {
        let lines: Vec<&str> = out.split("\r\n").collect();
        assert_eq!(rows, lines.len(), "rows does not match output {:?}", out);
        for line in lines {
            let w = util::text_width(&util::remove_codes(line));
            assert!(w < width, "line {:?} is {} wide (width {})", line, w, width);
        }
    }

    #[test]
    fn test_completion_list_rows() {
        // Regression: the row count was one too many when the number of
        // completions was a multiple of the columns (the display moved up an
        // extra row on every tab, sliding up the screen).
        for n in 1usize..=12 {
            let completions: Vec<String> = (0..n).map(|i| format!("item{:02}", i)).collect();
            let completions: Vec<&str> = completions.iter().map(|s| s.as_str()).collect();
            // 6 wide items + 2 spaces, 3 columns in 29 columns.
            let (rows, out) = completion_list(&completions, None, 30, 24);
            assert_eq!(rows, n.div_ceil(3), "{} completions", n);
            check_rows(rows, &out, 30);
        }
    }

    #[test]
    fn test_completion_list_exact_width() {
        // Rows that would exactly fill the terminal used to wrap on some
        // terminals.
        let (rows, out) = completion_list(&["aaaa", "bbbb", "cccc", "dddd"], None, 12, 24);
        check_rows(rows, &out, 12);
        assert_eq!(rows, 2);
    }

    #[test]
    fn test_completion_list_wide_and_long() {
        // Wide chars are measured in columns, not chars.
        let wide = "\u{1f980}\u{1f980}\u{1f980}";
        let (rows, out) = completion_list(&[wide, wide, wide, wide], None, 20, 24);
        check_rows(rows, &out, 20);
        // Completions wider than the terminal are truncated.
        let long = "x".repeat(100);
        let (rows, out) = completion_list(&[&long, "short"], Some(0), 20, 24);
        assert_eq!(rows, 2);
        check_rows(rows, &out, 20);
        assert!(out.contains(TRUNCATED));
    }

    #[test]
    fn test_completion_list_paging() {
        let completions: Vec<String> = (0..100).map(|i| format!("{:03}", i)).collect();
        let completions: Vec<&str> = completions.iter().map(|s| s.as_str()).collect();
        // 3 wide items (5 wide columns, the last without the gap) in 19
        // columns: 4 per row, 25 rows; at most 10 rows (9 + status).
        let (rows, out) = completion_list(&completions, None, 20, 10);
        assert_eq!(rows, 10);
        check_rows(rows, &out, 20);
        assert!(out.starts_with("000  001  002  003\r\n"), "{:?}", out);
        assert!(out.ends_with("[1-36 of 100]"));
        // The page with the highlighted completion is shown.
        let (rows, out) = completion_list(&completions, Some(50), 20, 10);
        assert_eq!(rows, 10);
        check_rows(rows, &out, 20);
        assert!(out.contains("050"));
        assert!(out.ends_with("[37-72 of 100]"));
        // Last (partial) page.
        let (rows, out) = completion_list(&completions, Some(99), 20, 10);
        check_rows(rows, &out, 20);
        assert!(out.ends_with("[73-100 of 100]"));
        assert_eq!(rows, 8);
        // Not enough room for a status row, just the highlighted row.
        let (rows, out) = completion_list(&completions, Some(5), 20, 1);
        assert_eq!(rows, 1);
        assert!(out.contains("005"));
        assert!(!out.contains("of 100"));
    }

    #[test]
    fn test_completion_list_descriptions() {
        // A description switches to the single-column layout, one candidate per
        // row, with the description left-aligned in its own column.
        let (rows, out) = completion_list_desc(
            &[("git", "version control"), ("gist", "publish gists")],
            None,
            40,
            24,
        );
        assert_eq!(rows, 2, "{:?}", out);
        assert!(out.contains("version control"), "{:?}", out);
        assert!(out.contains("publish gists"), "{:?}", out);
        // Both descriptions start at the same column (after "gist" + gap).
        let lines: Vec<&str> = out.split("\r\n").collect();
        // git (3) is padded to the width of gist (4), so the two text fields
        // differ by one space and the descriptions align.
        assert!(lines[0].contains("git   "), "{:?}", lines[0]);
        assert!(lines[1].contains("gist  "), "{:?}", lines[1]);
        check_rows(rows, &out, 40);
    }

    #[test]
    fn test_completion_list_desc_highlight_and_clip() {
        // The highlighted row is rendered (it gets an attribute, so the line
        // differs from an unhighlighted one).
        let (_, hl) = completion_list_desc(&[("aaa", "x"), ("bbb", "y")], Some(0), 40, 24);
        let (_, plain) = completion_list_desc(&[("aaa", "x"), ("bbb", "y")], None, 40, 24);
        assert_ne!(hl, plain, "highlight should add an attribute");
        // A long description is truncated to the width (with the marker).
        let long = "d".repeat(100);
        let (rows, out) = completion_list_desc(&[("cmd", long.as_str())], None, 20, 24);
        assert_eq!(rows, 1);
        check_rows(rows, &out, 20);
        assert!(out.contains(TRUNCATED), "{:?}", out);
    }

    #[test]
    fn test_completion_list_desc_paging() {
        // More candidates than rows: a page around the highlighted one, with a
        // status marker.
        let completions: Vec<(String, String)> = (0..100)
            .map(|i| (format!("{:03}", i), format!("desc {:03}", i)))
            .collect();
        let refs: Vec<(&str, &str)> = completions
            .iter()
            .map(|(t, d)| (t.as_str(), d.as_str()))
            .collect();
        let (rows, out) = completion_list_desc(&refs, None, 40, 10);
        assert_eq!(rows, 10);
        check_rows(rows, &out, 40);
        assert!(out.ends_with("]"), "{:?}", out);
        assert!(out.contains("of 100"), "{:?}", out);
        // The page with the highlighted candidate is shown.
        let (rows, out) = completion_list_desc(&refs, Some(50), 40, 10);
        assert_eq!(rows, 10);
        assert!(out.contains("050"), "{:?}", out);
    }

    #[test]
    fn test_show_lines_and_display() {
        let mut out = Vec::new();
        let mut buf = String::new();
        let mut term = Terminal::new(None, &mut buf, &mut out);
        let text = Buffer::from("line one\nline two");
        let m = Metrics::from_text("$ ", "line one\nline two", 4, 80);
        term.write_prompt("$ ").unwrap();
        term.show_lines(&text, None, m, false).unwrap();
        term.display(m, 0).unwrap();
        assert_eq!(term.term_cursor_line, 1);
        let s = String::from_utf8(out).unwrap();
        // Continuation lines are indented by the prompt width, then the cursor
        // moves up a row to column 6.
        assert!(
            s.starts_with("$ line one\r\n\x1B[2Cline two\x1B[1A\r\x1B[6C"),
            "{:?}",
            s
        );
    }

    #[test]
    fn test_display_pending_wrap() {
        let mut out = Vec::new();
        let mut buf = String::new();
        let mut term = Terminal::new(None, &mut buf, &mut out);
        let text = Buffer::from("abcdefgh");
        let m = Metrics::from_text("$ ", "abcdefgh", 8, 10);
        term.write_prompt("$ ").unwrap();
        term.show_lines(&text, None, m, false).unwrap();
        term.display(m, 2).unwrap();
        // Two completion rows plus the second row of the text.
        assert_eq!(term.term_cursor_line, 4);
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with("$ abcdefgh \r\r"), "{:?}", s);
    }

    #[test]
    fn test_search_display_multibyte() {
        // In search mode the buffer is the search term, its byte length does
        // not have to be a char boundary in the match (used to panic).
        let mut out = Vec::new();
        let mut buf = String::new();
        let mut term = Terminal::new(None, &mut buf, &mut out);
        let search = Buffer::from("\u{e9}");
        let found = Buffer::from("a\u{e9}b");
        let m = Metrics::from_text("$ ", "a\u{e9}b", 1, 80);
        term.show_lines(&search, Some(&found), m, true).unwrap();
        term.show_lines(&search, Some(&found), m, false).unwrap();
        term.display(m, 0).unwrap();
    }

    #[test]
    fn test_truncate_to_width() {
        assert_eq!("abc", truncate_to_width("abc", 3));
        assert_eq!("ab>", truncate_to_width("abcd", 3));
        assert_eq!("\u{1f980}>", truncate_to_width("\u{1f980}\u{1f980}", 3));
        assert_eq!(">", truncate_to_width("abc", 1));
        assert_eq!(displayed_completion("a\nb\tc"), "a?b?c");
        assert_eq!(displayed_completion("abc"), "abc");
    }

    #[test]
    fn test_multiline_autosuggestion_color() {
        // The suggestion lines after the buffer are drawn in the suggestion
        // color (they looked like typed text when the buffer ended with a
        // newline).
        let mut out = Vec::new();
        let mut buf = String::new();
        let mut term = Terminal::new(None, &mut buf, &mut out);
        let typed = Buffer::from("abc \\\n");
        let suggestion = Buffer::from("abc \\\ndef");
        let m = Metrics::from_text("$ ", "abc \\\ndef", 6, 80);
        term.show_lines(&typed, Some(&suggestion), m, false)
            .unwrap();
        term.display(m, 0).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with("abc \\\r\n\x1B[2C\x1B[38;5;3mdef"), "{:?}", s);
        // Suggestion starting in the middle of a line, then more lines.
        let mut out = Vec::new();
        let mut buf = String::new();
        let mut term = Terminal::new(None, &mut buf, &mut out);
        let typed = Buffer::from("ab");
        let suggestion = Buffer::from("abc\ndef");
        let m = Metrics::from_text("$ ", "abc\ndef", 2, 80);
        term.show_lines(&typed, Some(&suggestion), m, false)
            .unwrap();
        term.display(m, 0).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(
            s.starts_with("ab\x1B[38;5;3mc\r\n\x1B[2C\x1B[38;5;3mdef"),
            "{:?}",
            s
        );
    }

    #[test]
    fn test_carriage_return_in_buffer() {
        // A \r in the buffer is not written (it moved the cursor to the start
        // of the row and broke the layout).
        let mut out = Vec::new();
        let mut buf = String::new();
        let mut term = Terminal::new(None, &mut buf, &mut out);
        let text = Buffer::from("abcdefg\r\nxy");
        let m = Metrics::from_text("$ ", "abcdefg\r\nxy", 9, 10);
        assert_eq!(m.end, pos(1, 4));
        term.show_lines(&text, None, m, false).unwrap();
        term.display(m, 0).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with("abcdefg\r\n\x1B[2Cxy\r\x1B[3C"), "{:?}", s);
        let m = Metrics::from_text("$ ", "a\rb", 3, 10);
        assert_eq!(m.end, pos(0, 4));
    }

    #[test]
    fn test_zero_width_at_margin() {
        // Cursor before a zero width grapheme at the right margin is at the
        // start of the next row (a column past the margin was clamped).
        let text = format!("{}\u{200b}", "a".repeat(8));
        let m = Metrics::from_text("$ ", &text, 8, 10);
        assert_eq!(m.cursor, pos(1, 0));
    }

    #[test]
    fn test_metrics_wrapped_prompt_wide_char() {
        // A wide char in the prompt that does not fit at the end of the row
        // wraps early (the prompt is not 10 columns per row).
        let m = Metrics::from_text("\u{a7}abcdefgh\u{4e2d}>", "x", 1, 10);
        assert_eq!(m.cursor, pos(1, 4));
        // Readline style markers and colors in the prompt have no width.
        let m = Metrics::from_text("\x01\x1b[31m\x02$\x01\x1b(B\x1b[m\x02 ", "", 0, 80);
        assert_eq!(m.cursor, pos(0, 2));
    }

    #[test]
    fn test_tab_in_buffer() {
        // A tab is written as 4 spaces and laid out that way.
        let m = Metrics::from_text("$ ", "a\tb", 2, 80);
        assert_eq!(m.cursor, pos(0, 7));
        assert_eq!(m.end, pos(0, 8));
        // The spaces wrap one at a time like the terminal does.
        let m = Metrics::from_text("$ ", "abcdef\tb", 7, 10);
        assert_eq!(m.cursor, pos(1, 2));
        assert_eq!(m.end, pos(1, 3));
        let m = Metrics::from_text("$ ", "abcdef\tb", 6, 10);
        assert_eq!(m.cursor, pos(0, 8));
        let mut out = Vec::new();
        let mut buf = String::new();
        let mut term = Terminal::new(None, &mut buf, &mut out);
        let text = Buffer::from("a\tb");
        let m = Metrics::from_text("$ ", "a\tb", 2, 80);
        term.show_lines(&text, None, m, false).unwrap();
        term.display(m, 0).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with("a    b\r\x1B[7C"), "{:?}", s);
    }

    #[test]
    fn test_tab_in_prompt() {
        let mut out = Vec::new();
        let mut buf = String::new();
        let mut term = Terminal::new(None, &mut buf, &mut out);
        term.write_prompt("a\t$ ").unwrap();
        let m = Metrics::from_text("a\t$ ", "x", 1, 80);
        assert_eq!(m.cursor, pos(0, 8));
        term.show_lines(&Buffer::from("x"), None, m, false).unwrap();
        term.display(m, 0).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with("a    $ x"), "{:?}", s);
    }
}
