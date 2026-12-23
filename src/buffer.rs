use crate::grapheme_iter::GraphemeIter;
use std::fmt;
use std::io::{self, Write};
use unicode_segmentation::UnicodeSegmentation;

/// A modification performed on a `Buffer`. These are used for the purpose of undo/redo.
#[derive(Debug, Clone)]
pub enum Action {
    Insert { start: usize, text: String },
    Remove { start: usize, text: String },
    Noop { start: usize },
    StartGroup,
    EndGroup,
}

impl Action {
    /// Number of graphemes in text, start and the cursor positions are grapheme
    /// indexes (not byte offsets).
    fn grapheme_len(text: &str) -> usize {
        text.graphemes(true).count()
    }

    /// Apply this action to buf (redo), returns the cursor position the action
    /// leaves (start of the change) or None for group markers.
    pub fn do_on(&self, buf: &mut Buffer) -> Option<usize> {
        match *self {
            Action::Insert { start, ref text } => {
                buf.insert_raw(start, text);
                Some(start)
            }
            Action::Remove { start, ref text } => {
                buf.remove_raw(
                    start,
                    start + Self::grapheme_len(text),
                    RemoveMode::Unrecorded,
                );
                Some(start)
            }
            Action::Noop { start } => Some(start),
            Action::StartGroup | Action::EndGroup => None,
        }
    }

    /// Revert this action on buf, returns the cursor position the action was
    /// done at or None for group markers.
    pub fn undo(&self, buf: &mut Buffer) -> Option<usize> {
        match *self {
            Action::Insert { start, ref text } => {
                buf.remove_raw(
                    start,
                    start + Self::grapheme_len(text),
                    RemoveMode::Unrecorded,
                );
                Some(start)
            }
            Action::Remove { start, ref text } => {
                buf.insert_raw(start, text);
                Some(start)
            }
            Action::Noop { start } => Some(start),
            Action::StartGroup | Action::EndGroup => None,
        }
    }
}

/// How a removal is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RemoveMode {
    /// Not recorded for undo and does not change the register.
    Unrecorded,
    /// Recorded for undo and the removed text goes to the register.
    Recorded,
    /// Recorded for undo but the register is left alone.
    RecordedKeepRegister,
}

/// A buffer for text in the line editor.
///
/// It keeps track of each action performed on it for use with undo/redo.
#[derive(Debug, Clone)]
pub struct Buffer {
    data: String,
    // Recorded actions with the byte offset they were done at.  Undo/redo use
    // the byte offset, the grapheme index of a position can change when an
    // edit merges or splits graphemes (combining chars, flags, ZWJ sequences).
    actions: Vec<(Action, usize)>,
    undone_actions: Vec<(Action, usize)>,
    register: Option<String>,
    curr_num_graphemes: usize,
    grapheme_indices: Vec<usize>,
}

impl PartialEq for Buffer {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data
    }
}

impl Eq for Buffer {}

impl From<Buffer> for String {
    fn from(buf: Buffer) -> Self {
        buf.data
    }
}

impl From<String> for Buffer {
    fn from(s: String) -> Self {
        s.chars().collect()
    }
}

impl<'a> From<&'a str> for Buffer {
    fn from(s: &'a str) -> Self {
        s.chars().collect()
    }
}

impl fmt::Display for Buffer {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.data)
    }
}

impl FromIterator<char> for Buffer {
    fn from_iter<T: IntoIterator<Item = char>>(t: T) -> Self {
        let str = t.into_iter().collect::<String>();
        let g_idxs = Buffer::string_to_grapheme_indices(&str);
        Buffer {
            data: str,
            actions: Vec::new(),
            undone_actions: Vec::new(),
            register: None,
            curr_num_graphemes: g_idxs.len(),
            grapheme_indices: g_idxs,
        }
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

impl Buffer {
    pub fn new() -> Self {
        Buffer {
            data: String::new(),
            actions: Vec::new(),
            undone_actions: Vec::new(),
            register: None,
            curr_num_graphemes: 0,
            grapheme_indices: Vec::new(),
        }
    }

    pub fn clear_actions(&mut self) {
        self.actions.clear();
        self.undone_actions.clear();
    }

    /// The number of recorded edits (changes when the text is changed,
    /// undone or redone, not with undo groups or edits of nothing).
    pub(crate) fn num_actions(&self) -> usize {
        self.actions
            .iter()
            .filter(|(a, _)| matches!(a, Action::Insert { .. } | Action::Remove { .. }))
            .count()
    }

    pub fn start_undo_group(&mut self) {
        self.actions.push((Action::StartGroup, 0));
    }

    pub fn end_undo_group(&mut self) {
        self.actions.push((Action::EndGroup, 0));
    }

    pub fn undo(&mut self) -> Option<usize> {
        use Action::*;

        let mut old_cursor_pos = None;
        let mut group_nest = 0;
        let mut group_count = 0;
        while let Some((act, byte)) = self.actions.pop() {
            if let Some(pos) = self.undo_at(&act, byte) {
                old_cursor_pos = Some(pos)
            }
            self.undone_actions.push((act.clone(), byte));
            match act {
                EndGroup => {
                    group_nest += 1;
                    group_count = 0;
                }
                StartGroup => group_nest -= 1,
                // count the actions in this group so we can ignore empty groups below
                _ => group_count += 1,
            }

            // if we aren't in a group, and the last group wasn't empty
            if group_nest == 0 && group_count > 0 {
                break;
            }
        }
        old_cursor_pos
    }

    pub fn redo(&mut self) -> Option<usize> {
        use Action::*;

        let mut old_cursor_pos = None;
        let mut group_nest = 0;
        let mut group_count = 0;
        while let Some((act, byte)) = self.undone_actions.pop() {
            if let Some(pos) = self.redo_at(&act, byte) {
                old_cursor_pos = Some(pos)
            }
            self.actions.push((act.clone(), byte));
            match act {
                StartGroup => {
                    group_nest += 1;
                    group_count = 0;
                }
                EndGroup => group_nest -= 1,
                // count the actions in this group so we can ignore empty groups below
                _ => group_count += 1,
            }

            // if we aren't in a group, and the last group wasn't empty
            if group_nest == 0 && group_count > 0 {
                break;
            }
        }
        old_cursor_pos
    }

    pub fn revert(&mut self) -> bool {
        if self.actions.is_empty() {
            return false;
        }

        while self.undo().is_some() {}
        true
    }

    /// Record act, done at byte offset byte.
    fn push_action(&mut self, act: Action, byte: usize) {
        self.actions.push((act, byte));
        self.undone_actions.clear();
    }

    /// Byte offset of grapheme idx (the end of the data if past the end).
    fn byte_offset(&self, idx: usize) -> usize {
        self.grapheme_indices
            .get(idx)
            .copied()
            .unwrap_or(self.data.len())
    }

    /// Index of the grapheme that starts at (or first after) byte.
    fn grapheme_at_byte(&self, byte: usize) -> usize {
        self.grapheme_indices.partition_point(|&o| o < byte)
    }

    /// Remove text at byte if it is there.
    fn remove_text_at(&mut self, byte: usize, text: &str) {
        if self.data.get(byte..).is_some_and(|d| d.starts_with(text)) {
            self.data.replace_range(byte..byte + text.len(), "");
            self.recompute_size();
        }
    }

    /// Insert text at byte if it is a valid position.
    fn insert_text_at(&mut self, byte: usize, text: &str) {
        if self.data.is_char_boundary(byte) {
            self.data.insert_str(byte, text);
            self.recompute_size();
        }
    }

    /// Undo a recorded action done at byte, returns the cursor position.
    fn undo_at(&mut self, act: &Action, byte: usize) -> Option<usize> {
        match act {
            Action::Insert { text, .. } => {
                self.remove_text_at(byte, text);
                Some(self.grapheme_at_byte(byte))
            }
            Action::Remove { text, .. } => {
                self.insert_text_at(byte, text);
                Some(self.grapheme_at_byte(byte))
            }
            Action::Noop { start } => Some(*start),
            Action::StartGroup | Action::EndGroup => None,
        }
    }

    /// Redo a recorded action done at byte, returns the cursor position.
    fn redo_at(&mut self, act: &Action, byte: usize) -> Option<usize> {
        match act {
            Action::Insert { text, .. } => {
                self.insert_text_at(byte, text);
                Some(self.grapheme_at_byte(byte))
            }
            Action::Remove { text, .. } => {
                self.remove_text_at(byte, text);
                Some(self.grapheme_at_byte(byte))
            }
            Action::Noop { start } => Some(*start),
            Action::StartGroup | Action::EndGroup => None,
        }
    }

    pub fn is_last_arg_newline(&self) -> bool {
        let mut iter = self
            .data
            .split_word_bounds()
            .filter(|s| !s.is_empty())
            .rev();
        let last = iter.next().map_or("", |s| s);
        let next_last = iter.next().map_or("", |s| s);
        last == "\n" || (last == "\r" && next_last == "\n")
    }

    /// The last whitespace separated word of the buffer (like a shell's last
    /// argument).
    pub fn last_arg(&self) -> Option<&str> {
        self.data.split_whitespace().next_back()
    }

    pub fn num_lines(&self) -> usize {
        self.lines().count()
    }

    pub fn num_graphemes(&self) -> usize {
        self.curr_num_graphemes
    }

    pub fn lines(&self) -> impl Iterator<Item = &str> + '_ {
        self.data.split('\n')
    }

    pub fn num_bytes(&self) -> usize {
        self.data.len()
    }

    fn get_grapheme(&self, cursor: usize) -> Option<&str> {
        GraphemeIter::new(&self.data, &self.grapheme_indices, 0, self.num_graphemes()).get(cursor)
    }

    /// The grapheme before position cursor, None if cursor is 0 or past the end.
    pub fn grapheme_before(&self, cursor: usize) -> Option<&str> {
        cursor.checked_sub(1).and_then(|c| self.get_grapheme(c))
    }

    pub fn grapheme_after(&self, cursor: usize) -> Option<&str> {
        self.get_grapheme(cursor)
    }

    /// Returns the graphemes removed. Does not register as an action in the undo/redo
    /// buffer or in the buffer's register.
    ///
    /// Note that this will confuse undo/redo if there are recorded actions
    /// after start.
    pub fn remove_unrecorded(&mut self, start: usize, end: usize) {
        self.remove_raw(start, end, RemoveMode::Unrecorded);
    }

    /// Remove graphemes start..end, the removed text goes into the register.
    /// Returns the number of graphemes removed.
    pub fn remove(&mut self, start: usize, end: usize) -> usize {
        let orig_len = self.num_graphemes();
        self.remove_raw(start, end, RemoveMode::Recorded);
        orig_len - self.num_graphemes()
    }

    /// Remove graphemes start..end without changing the register (it is still
    /// recorded for undo).  Returns the number of graphemes removed.
    /// The register (deleted or yanked text that paste inserts).
    pub fn register(&self) -> Option<&str> {
        self.register.as_deref()
    }

    pub fn remove_keep_register(&mut self, start: usize, end: usize) -> usize {
        let orig_len = self.num_graphemes();
        self.remove_raw(start, end, RemoveMode::RecordedKeepRegister);
        orig_len - self.num_graphemes()
    }

    /// Insert contents of register to the right or to the left of the provided start index in the
    /// current buffer
    /// and return length of text inserted.
    pub fn insert_register_around_idx(
        &mut self,
        mut idx: usize,
        count: usize,
        right: bool,
    ) -> usize {
        let mut inserted = 0;
        if let Some(text) = self.register.as_ref()
            && !text.is_empty()
        {
            let orig_len = self.num_graphemes();
            if orig_len > idx && right {
                // insert to right of cursor
                idx += 1;
            }

            let text = if count > 1 {
                let mut full_text = String::with_capacity(text.len() * count);
                for _i in 0..count {
                    full_text.push_str(text);
                }
                full_text
            } else {
                text.to_owned()
            };
            self.insert_action(Action::Insert { start: idx, text });
            let new_len = self.num_graphemes();
            inserted = new_len - orig_len;
        }
        inserted
    }

    pub fn insert_str(&mut self, start: usize, text: &str) -> usize {
        let orig_len = self.num_graphemes();
        let text = text.to_owned();
        let act = Action::Insert { start, text };
        self.insert_action(act);
        let new_len = self.num_graphemes();
        new_len - orig_len
    }

    pub fn insert<'a, I>(&mut self, start: usize, text: I) -> usize
    where
        I: Iterator<Item = &'a char>,
    {
        let text: String = text.collect::<String>();
        self.insert_str(start, &text)
    }

    /// Do act and record it for undo.
    pub fn insert_action(&mut self, act: Action) {
        let byte = match act {
            Action::Insert { start, .. } | Action::Remove { start, .. } => self.byte_offset(start),
            _ => 0,
        };
        act.do_on(self);
        self.push_action(act, byte);
    }

    /// If other starts with this buffer (an autosuggestion for instance)
    /// append the rest of other, otherwise append all of other.  Returns the
    /// number of graphemes added.
    pub fn append_buffer(&mut self, other: &Buffer) -> usize {
        // Compare bytes, the last grapheme of this buffer can merge with the
        // rest (a combining accent for instance).
        let rest = other
            .data
            .strip_prefix(self.data.as_str())
            .unwrap_or(&other.data);
        if rest.is_empty() {
            return 0;
        }
        let rest = rest.to_string();
        self.insert_str(self.num_graphemes(), &rest)
    }

    /// Replace the contents of this buffer with other (recorded for undo, the
    /// register is not changed).
    pub fn copy_buffer(&mut self, other: &Buffer) -> usize {
        self.remove_keep_register(0, self.curr_num_graphemes);
        self.insert_str(0, &other.data)
    }

    pub fn range_graphemes_all(&self) -> GraphemeIter<'_> {
        GraphemeIter::new(&self.data, &self.grapheme_indices, 0, self.num_graphemes())
    }

    pub fn range_graphemes_until(&self, until: usize) -> GraphemeIter<'_> {
        GraphemeIter::new(&self.data, &self.grapheme_indices, 0, until)
    }

    pub fn range_graphemes_from(&self, start: usize) -> GraphemeIter<'_> {
        GraphemeIter::new(
            &self.data,
            &self.grapheme_indices,
            start,
            self.num_graphemes(),
        )
    }

    /// Graphemes start..end as a string slice (clamped to the buffer).
    pub fn range(&self, start: usize, end: usize) -> &str {
        self.range_graphemes(start, end).slice()
    }

    /// Iterator over graphemes start..end (clamped to the buffer).
    pub fn range_graphemes(&self, start: usize, end: usize) -> GraphemeIter<'_> {
        GraphemeIter::new(&self.data, &self.grapheme_indices, start, end)
    }

    /// Display width of each line (split on '\n' like [`Buffer::lines`]) up
    /// to grapheme until.  Text ending with a newline has a final empty line.
    pub fn line_width_until(&self, until: usize) -> impl Iterator<Item = usize> + '_ {
        self.range_graphemes(0, until)
            .slice()
            .split('\n')
            .map(crate::util::text_width)
    }

    /// Display width of each line (split on '\n' like [`Buffer::lines`]).
    pub fn line_widths(&self) -> impl Iterator<Item = usize> + '_ {
        self.lines().map(crate::util::text_width)
    }

    pub fn truncate(&mut self, num: usize) {
        self.remove(num, self.num_graphemes());
    }

    pub fn print<W>(&self, out: &mut W) -> io::Result<()>
    where
        W: Write,
    {
        out.write_all(self.as_bytes())
    }

    fn as_bytes(&self) -> &[u8] {
        self.data.as_bytes()
    }

    /// Takes other buffer, measures its length and prints this buffer from the point where
    /// the other stopped.
    /// Used to implement autosuggestions.
    pub fn print_rest<W>(&self, out: &mut W, after: usize) -> io::Result<usize>
    where
        W: Write,
    {
        let mut ret = 0;
        if self.curr_num_graphemes != 0
            && let Some(&offset) = self.grapheme_indices.get(after)
        {
            let bytes = &self.data.as_bytes()[offset..];
            out.write_all(bytes)?;
            ret = bytes.len();
        }
        Ok(ret)
    }

    pub fn yank(&mut self, start: usize, end: usize) {
        let slice = self.range_graphemes(start, end).collect::<String>();
        self.register = Some(slice);
    }

    fn string_to_grapheme_indices(str: &str) -> Vec<usize> {
        str.grapheme_indices(true)
            .map(|o| o.0)
            .collect::<Vec<usize>>()
    }

    fn to_graphemes_indices(&self) -> Vec<usize> {
        Self::string_to_grapheme_indices(&self.data)
    }

    /// done after an insert/remove for two reasons:
    /// 1. the number of graphemes may change
    /// 2. knowing the length of the buffer in graphemes is an important
    ///    constant for callers to reference.
    fn recompute_size(&mut self) {
        if self.data.is_empty() {
            self.curr_num_graphemes = 0;
            self.grapheme_indices.clear();
        } else {
            self.grapheme_indices = self.to_graphemes_indices();
            self.curr_num_graphemes = self.grapheme_indices.len();
        }
    }

    /// Push ch onto the end of the buffer.
    pub fn push(&mut self, ch: char) {
        self.data.push(ch);
        self.recompute_size();
    }

    fn remove_raw(&mut self, start: usize, end: usize, mode: RemoveMode) {
        let num_graphemes = self.num_graphemes();
        let end = end.min(num_graphemes);
        if start < end {
            let start_idx = self.grapheme_indices[start];
            let end_idx = self
                .grapheme_indices
                .get(end)
                .copied()
                .unwrap_or(self.data.len());
            let text: String = self.data.drain(start_idx..end_idx).collect();
            self.recompute_size();
            if mode == RemoveMode::Recorded {
                self.register = Some(text.clone());
            }
            if mode != RemoveMode::Unrecorded {
                self.push_action(Action::Remove { start, text }, start_idx);
            }
        } else if mode != RemoveMode::Unrecorded {
            self.push_action(Action::Noop { start }, 0);
        }
    }

    fn insert_raw(&mut self, start: usize, new_graphemes: &str) {
        if start >= self.num_graphemes() {
            let len = self.data.len();
            self.data.insert_str(len, new_graphemes);
        } else {
            let offset = self.grapheme_indices.get(start);
            if let Some(offset) = offset {
                self.data.insert_str(*offset, new_graphemes);
            }
        }
        self.recompute_size();
    }

    /// Check if the other buffer starts with the same content as this one.
    /// Used to implement autosuggestions.
    pub fn starts_with(&self, other: &Buffer) -> bool {
        let other = &other.data;
        let this = &self.data;
        let other_len = other.len();
        let self_len = this.len();
        if !other.is_empty() && self_len != other_len {
            this.starts_with(other)
        } else {
            false
        }
    }

    /// Check if the buffer contains pattern.
    /// Used to implement history search.
    pub fn contains(&self, other: &Buffer) -> bool {
        let other = &other.data;
        if other.is_empty() {
            false
        } else {
            self.data.contains(other)
        }
    }

    /// Return true if the buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Returns the first grapheme of the buffer or None if empty.
    pub fn first(&self) -> Option<&str> {
        self.range_graphemes_all().next()
    }

    /// Returns the last grapheme of the buffer or None if empty.
    pub fn last(&self) -> Option<&str> {
        self.range_graphemes_all().next_back()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_insert() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        assert_eq!(String::from(buf), "abcdefg");
    }

    #[test]
    fn test_truncate_empty() {
        let mut buf = Buffer::new();
        buf.truncate(0);
        assert_eq!(String::from(buf), "");
    }

    #[test]
    fn test_truncate_all() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        buf.truncate(0);
        assert_eq!(String::from(buf), "");
    }

    #[test]
    fn test_truncate_end() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        let end = buf.num_graphemes();
        buf.truncate(end);
        assert_eq!(String::from(buf), "abcdefg");
    }

    #[test]
    fn test_truncate_part() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        buf.truncate(3);
        assert_eq!(String::from(buf), "abc");
    }

    #[test]
    fn test_truncate_empty_undo() {
        let mut buf = Buffer::new();
        buf.truncate(0);
        buf.undo();
        assert_eq!(String::from(buf), "");
    }

    #[test]
    fn test_truncate_all_then_undo() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        buf.truncate(0);
        buf.undo();
        assert_eq!(String::from(buf), "abcdefg");
    }

    #[test]
    fn test_truncate_end_then_undo() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        let end = buf.num_graphemes();
        buf.truncate(end);
        buf.undo();
        assert_eq!(String::from(buf), "abcdefg");
    }

    #[test]
    fn test_truncate_part_then_undo() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        buf.truncate(3);
        buf.undo();
        assert_eq!(String::from(buf), "abcdefg");
    }

    #[test]
    fn test_revert_undo_group() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        buf.start_undo_group();
        buf.remove(0, 1);
        buf.remove(0, 1);
        buf.remove(0, 1);
        buf.end_undo_group();
        assert_eq!(String::from(buf.clone()), "defg");
        assert!(buf.revert());
        assert_eq!(String::from(buf), "");
    }

    #[test]
    fn test_clear_undo_group() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        buf.start_undo_group();
        buf.remove(0, 1);
        buf.remove(0, 1);
        buf.remove(0, 1);
        buf.end_undo_group();
        buf.clear_actions();
        buf.revert();
        assert!(buf.undo().is_none());
        assert_eq!(String::from(buf), "defg");
    }

    #[test]
    fn test_undo_group() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        buf.start_undo_group();
        buf.remove(0, 1);
        buf.remove(0, 1);
        buf.remove(0, 1);
        buf.end_undo_group();
        assert!(buf.undo().is_some());
        assert_eq!(String::from(buf), "abcdefg");
    }

    #[test]
    fn test_redo_group() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        buf.start_undo_group();
        buf.remove(0, 1);
        buf.remove(0, 1);
        buf.remove(0, 1);
        buf.end_undo_group();
        assert!(buf.undo().is_some());
        assert!(buf.redo().is_some());
        assert_eq!(String::from(buf), "defg");
    }

    #[test]
    fn test_nested_undo_group() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        buf.start_undo_group();
        buf.remove(0, 1);
        buf.start_undo_group();
        buf.remove(0, 1);
        buf.end_undo_group();
        buf.remove(0, 1);
        buf.end_undo_group();
        assert!(buf.undo().is_some());
        assert_eq!(String::from(buf), "abcdefg");
    }

    #[test]
    fn test_nested_redo_group() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        buf.start_undo_group();
        buf.remove(0, 1);
        buf.start_undo_group();
        buf.remove(0, 1);
        buf.end_undo_group();
        buf.remove(0, 1);
        buf.end_undo_group();
        assert!(buf.undo().is_some());
        assert!(buf.redo().is_some());
        assert_eq!(String::from(buf), "defg");
    }

    #[test]
    fn test_starts_with() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        let mut buf2 = Buffer::new();
        buf2.insert(0, ['a', 'b', 'c'].iter());
        assert!(buf.starts_with(&buf2));
    }

    #[test]
    fn test_does_not_start_with() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c'].iter());
        let mut buf2 = Buffer::new();
        buf2.insert(0, ['a', 'b', 'c'].iter());
        assert!(!buf.starts_with(&buf2));
    }

    #[test]
    fn test_is_not_match2() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        let mut buf2 = Buffer::new();
        buf2.insert(0, ['x', 'y', 'z'].iter());
        assert!(!buf.starts_with(&buf2));
    }

    #[test]
    fn test_partial_eq() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        let mut buf2 = Buffer::new();
        buf2.insert(0, ['x', 'y', 'z'].iter());
        assert!(!buf.eq(&buf2));
        let mut buf3 = Buffer::new();
        buf3.insert(0, ['x', 'y', 'z'].iter());
        assert!(buf2.eq(&buf3));
    }

    #[test]
    fn test_contains() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        let mut buf2 = Buffer::new();
        buf2.insert(0, ['a', 'b', 'c'].iter());
        assert!(buf.contains(&buf2));
        let mut buf2 = Buffer::new();
        buf2.insert(0, ['c', 'd', 'e'].iter());
        assert!(buf.contains(&buf2));
        let mut buf2 = Buffer::new();
        buf2.insert(0, ['e', 'f', 'g'].iter());
        assert!(buf.contains(&buf2));
        let empty_buf = Buffer::default();
        assert!(!buf.contains(&empty_buf));
    }

    #[test]
    fn test_does_not_contain() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        let mut buf2 = Buffer::new();
        buf2.insert(0, ['x', 'b', 'c'].iter());
        assert!(!buf.contains(&buf2));
        let mut buf2 = Buffer::new();
        buf2.insert(0, ['a', 'b', 'd'].iter());
        assert!(!buf.contains(&buf2));
    }

    #[test]
    fn test_print() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        let mut out: Vec<u8> = vec![];
        buf.print(&mut out).unwrap();
        assert_eq!(out.len(), 7);
        let mut str = String::new();
        for x in out {
            str.push(x as char);
        }
        assert_eq!(str, String::from("abcdefg"));
    }

    #[test]
    fn test_print_rest() {
        let mut buf = Buffer::new();
        buf.insert(0, ['a', 'b', 'c', 'd', 'e', 'f', 'g'].iter());
        let mut buf2 = Buffer::new();
        buf2.insert(0, ['a', 'b', 'c'].iter());
        let mut out: Vec<u8> = vec![];
        buf.print_rest(&mut out, buf2.data.len()).unwrap();
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn test_append() {
        let orig = String::from("hello string \u{938}\u{94d}\u{924}\u{947}");
        let mut buf0 = Buffer::from(orig.clone());
        let append = "\u{938}\u{94d}\u{924}\u{947}a";
        let buf1 = Buffer::from(append);
        buf0.append_buffer(&buf1);
        assert_eq!(Buffer::from(orig + append), buf0);
    }

    #[test]
    fn test_first() {
        // Since Unicode 15.1 this conjunct is a single grapheme cluster.
        let s = "\u{938}\u{94d}\u{924}\u{947} hello string";
        let buf = Buffer::from(s);
        assert_eq!(Some("\u{938}\u{94d}\u{924}\u{947}"), buf.first());
        let buf = Buffer::from("\u{924}\u{947}abc");
        assert_eq!(Some("\u{924}\u{947}"), buf.first());
        assert_eq!(Some("c"), buf.last());
        let buf = Buffer::new();
        assert_eq!(None, buf.first());
        assert_eq!(None, buf.last());
    }

    #[test]
    fn test_push() {
        let s = "hello string \u{938}\u{94d}\u{924}\u{947}";
        let mut buf = Buffer::from(s);
        buf.push('a');
        let last_arg = buf.last_arg();
        assert!(last_arg.is_some());
        let s = "\u{938}\u{94d}\u{924}\u{947}a";
        assert_eq!(s, last_arg.unwrap());
        let buf = Buffer::from(s);
        let v = buf.as_bytes();
        assert_eq!(
            vec![
                224, 164, 184, 224, 165, 141, 224, 164, 164, 224, 165, 135, 97
            ],
            v
        );
    }

    #[test]
    fn test_range_chars() {
        let orig = "('\u{928}' '\u{92e}' '\u{938}\u{94d}' '\u{924}\u{947}')";
        let buf = Buffer::from(orig);
        let trim = "('\u{928}' '\u{92e}' '\u{938}\u{94d}' '";
        let str: String = buf.range_graphemes(0, 14).into();
        assert_eq!(trim, str);

        let str: &str = buf.range(0, 14);
        assert_eq!(trim, str);
    }

    #[test]
    fn test_whole_range_chars() {
        let orig = "('\u{928}' '\u{92e}' '\u{938}\u{94d}' '\u{924}\u{947}')";
        let buf = Buffer::from(orig);
        let str: String = buf.range_graphemes(0, 42).into();
        assert_eq!(orig, str);

        let str: &str = buf.range(0, 42);
        assert_eq!(orig, str);
    }

    #[test]
    fn test_range_graphemes_on_empty() {
        let orig = "";
        let buf = Buffer::from(orig);
        let str: String = buf.range_graphemes(5, 14).into();
        assert_eq!(orig, str);

        let str: &str = buf.range(5, 14);
        assert_eq!(orig, str);
    }

    #[test]
    fn test_noop() {
        let orig = "";
        let mut buf = Buffer::from(orig);
        let start = 0;
        let act = Action::Noop { start };
        let ret = act.do_on(&mut buf);
        assert_eq!(start, ret.unwrap());
    }

    #[test]
    fn test_newlines() {
        let orig = "elemeno\\\n";
        let buf = Buffer::from(orig);
        assert_eq!(2, buf.num_lines());
        for (i, line) in buf.lines().enumerate() {
            if i == 0 {
                assert_eq!("elemeno\\", line);
            } else if i == 1 {
                assert_eq!("", line);
            } else {
                panic!("There should only be two elements in the buffer!");
            }
        }
    }

    #[test]
    fn test_undo_redo_multibyte() {
        // Undo used the byte length of the text as a grapheme count.
        let mut buf = Buffer::from("abc");
        buf.insert_str(0, "\u{e9}");
        assert_eq!(buf.to_string(), "\u{e9}abc");
        assert_eq!(buf.undo(), Some(0));
        assert_eq!(buf.to_string(), "abc");
        assert_eq!(buf.redo(), Some(0));
        assert_eq!(buf.to_string(), "\u{e9}abc");

        let mut buf = Buffer::from("x\u{1f469}\u{200d}\u{1f4bb}yz");
        assert_eq!(buf.num_graphemes(), 4);
        assert_eq!(buf.remove(1, 2), 1);
        assert_eq!(buf.to_string(), "xyz");
        assert_eq!(buf.undo(), Some(1));
        assert_eq!(buf.to_string(), "x\u{1f469}\u{200d}\u{1f4bb}yz");
        // Redo of a removal leaves the cursor at the removal.
        assert_eq!(buf.redo(), Some(1));
        assert_eq!(buf.to_string(), "xyz");
    }

    #[test]
    fn test_remove_keep_register() {
        let mut buf = Buffer::from("hello world");
        buf.yank(0, 5);
        assert_eq!(buf.remove_keep_register(5, 11), 6);
        assert_eq!(buf.to_string(), "hello");
        // The register still has the yank.
        let n = buf.insert_register_around_idx(5, 1, false);
        assert_eq!(n, 5);
        assert_eq!(buf.to_string(), "hellohello");
        buf.undo();
        buf.undo();
        assert_eq!(buf.to_string(), "hello world");
        // remove() does set the register.
        let mut buf = Buffer::from("abc");
        buf.remove(0, 1);
        buf.insert_register_around_idx(1, 2, false);
        assert_eq!(buf.to_string(), "baac");
    }

    #[test]
    fn test_out_of_range() {
        let mut buf = Buffer::from("abc");
        assert_eq!(buf.grapheme_before(0), None);
        assert_eq!(buf.grapheme_before(1), Some("a"));
        assert_eq!(buf.grapheme_after(3), None);
        assert_eq!(buf.range(2, 10), "c");
        assert_eq!(buf.range(5, 10), "");
        assert_eq!(buf.range(2, 1), "");
        assert_eq!(buf.range_graphemes_until(0).count(), 0);
        assert_eq!(buf.remove(2, 10), 1);
        assert_eq!(buf.remove(5, 10), 0);
        assert_eq!(buf.to_string(), "ab");
        // Removing nothing is a noop for undo.
        assert_eq!(buf.undo(), Some(5));
        assert_eq!(buf.undo(), Some(2));
        assert_eq!(buf.to_string(), "abc");
    }

    #[test]
    fn test_line_widths() {
        let buf = Buffer::from("ab\n\u{1f980}\n");
        assert_eq!(buf.line_widths().collect::<Vec<_>>(), vec![2, 2, 0]);
        assert_eq!(buf.line_width_until(3).collect::<Vec<_>>(), vec![2, 0]);
        assert_eq!(buf.num_lines(), 3);
    }

    #[test]
    fn test_undo_redo_merging_graphemes() {
        // A combining char merges with the previous grapheme.
        let mut buf = Buffer::from("e");
        assert_eq!(buf.insert_str(1, "\u{301}"), 0);
        assert_eq!(buf.num_graphemes(), 1);
        assert_eq!(buf.undo(), Some(1));
        assert_eq!(buf.to_string(), "e");
        assert_eq!(buf.redo(), Some(1));
        assert_eq!(buf.to_string(), "e\u{301}");
        // Two regional indicators make one flag.
        let mut buf = Buffer::from("\u{1f1fa}");
        buf.insert_str(1, "\u{1f1f8}");
        assert_eq!(buf.num_graphemes(), 1);
        buf.undo();
        assert_eq!(buf.to_string(), "\u{1f1fa}");
        // Removing a grapheme between two indicators merges them, undo puts
        // the text back in the right place.
        let mut buf = Buffer::from("ab\u{1f1fa}x\u{1f1f8}");
        assert_eq!(buf.remove(3, 4), 2);
        assert_eq!(buf.to_string(), "ab\u{1f1fa}\u{1f1f8}");
        assert_eq!(buf.undo(), Some(3));
        assert_eq!(buf.to_string(), "ab\u{1f1fa}x\u{1f1f8}");
        assert_eq!(buf.redo(), Some(3));
        assert_eq!(buf.to_string(), "ab\u{1f1fa}\u{1f1f8}");
        assert_eq!(buf.undo(), Some(3));
        assert_eq!(buf.to_string(), "ab\u{1f1fa}x\u{1f1f8}");
    }

    #[test]
    fn test_append_buffer_merging() {
        // A decomposed accent after the buffer merges with its last grapheme.
        let mut buf = Buffer::from("cd Cafe");
        buf.append_buffer(&Buffer::from("cd Cafe\u{301}"));
        assert_eq!(buf.to_string(), "cd Cafe\u{301}");
        let mut buf = Buffer::from("cafe");
        buf.append_buffer(&Buffer::from("cafe\u{301} au lait"));
        assert_eq!(buf.to_string(), "cafe\u{301} au lait");
        // Same content appends nothing.
        let mut buf = Buffer::from("abc");
        assert_eq!(buf.append_buffer(&Buffer::from("abc")), 0);
        assert_eq!(buf.to_string(), "abc");
        // Not a continuation, append all of it.
        assert_eq!(buf.append_buffer(&Buffer::from("ab")), 2);
        assert_eq!(buf.to_string(), "abcab");
    }

    #[test]
    fn test_copy_buffer_keeps_register() {
        let mut buf = Buffer::from("one two");
        buf.remove(3, 7);
        buf.copy_buffer(&Buffer::from("other"));
        assert_eq!(buf.to_string(), "other");
        buf.insert_register_around_idx(5, 1, false);
        assert_eq!(buf.to_string(), "other two");
    }
}
