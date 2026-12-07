# Changelog

## 0.8.0

Maintenance release: modernized the crate, trimmed dependencies and fixed a
number of bugs.  There are a few small API additions and some behavior changed
where it was buggy (noted below).

### Toolchain and dependencies

- Rust edition 2024, MSRV (`rust-version`) is now 1.97.
- Uses sl-console 0.11 (`modernize-2024` branch for now).
- Removed the unused `bytecount` dependency and the `regex` dev-dependency
  (only used by the example).
- Updated `unicode-width` to 0.2 and `unicode-segmentation` to 1.12.  Note that
  newer Unicode versions changed some grapheme clusters, e.g. Indic conjuncts
  like `स्ते` are now a single grapheme (Unicode 15.1).

### Bug fixes

- Tabbing through completions could slide the screen up (each redraw moved the
  cursor one row too far up and cleared output above the prompt) when the
  number of completions was a multiple of the number of columns.  The
  completion list is now width aware (wide chars), never writes to the last
  column (rows that exactly filled the terminal wrapped on some terminals),
  truncates completions wider than the terminal with `…` and pages (around the
  highlighted completion, with a `[first-last of total]` status row) when it
  does not fit on the screen instead of scrolling the prompt away.
- Cycling through completions redraws once per Tab instead of three times
  (flicker).
- Cursor placement is now computed per grapheme with display widths: wide
  chars that wrap early, prompts with wide chars (the prompt width was the
  number of graphemes), lines ending exactly at the right margin (works on
  terminals with and without deferred wrap), an empty prompt (the display
  moved down a row on every key) and a long prompt.
- Enter while an autosuggestion was shown computed the layout with the
  autosuggestion but did not draw it, which could leave the cursor on the
  wrong row before the newline.
- Autosuggestions on multi-line buffers were colored from the wrong position
  and suggested lines after a buffer ending in a newline looked like typed
  text.
- A carriage return in the buffer (e.g. from a pasted or loaded CRLF line) is
  no longer written to the terminal, it moved the cursor and broke the
  layout.
- History search with a non-ASCII search term could panic while drawing.
- `remove_codes` (prompt width) now handles all CSI final bytes and OSC
  sequences terminated with ST.
- Multi-line history entries were split into one entry per line when the
  history file was loaded (#24).  See the history file format below.
- Entries starting with `#` were dropped when the history file was loaded and
  an invalid UTF-8 line stopped loading the rest of the file.
- `History::commit_to_file` wrote "throwaway" items to the file and left the
  saved file size stale (causing an unneeded reload).
- Vi: an esc sequence (e.g. `jk`, `Vi::set_esc_sequence`) in pasted text left
  insert mode (#16).  The sequence is now only recognized if no more input was
  already waiting when the first key was read.
- Vi: the esc sequence with a count (`3ijk`) deleted count chars instead of
  one and repeated the first key of the sequence, its first key was part of
  what `.` repeats, and undo after it removed the wrong text (the deletion was
  not recorded).  Accepting an autosuggestion between the two keys deleted the
  last char of the suggestion.  It used the system clock (could panic if it went backwards)
  instead of a monotonic clock.
- Vi: Ctrl-R (redo) in normal mode started a history search.  Ctrl-R is still
  history search in insert mode.
- Undo/redo used the byte length of the text as a grapheme count, so undoing
  typed non-ASCII chars removed too much.  Undo/redo now use the byte offset
  of the change, so edits that merge or split graphemes (combining accents,
  flags, ZWJ sequences typed a code point at a time) undo correctly.  Redo of
  a deletion now leaves the cursor at the deletion.
- The newline inserted by Enter on a continued line (e.g. ending in `\`) is
  recorded for undo.
- Emacs: Alt-Backspace did nothing (sl-console reports it as Backspace with
  Alt), Alt-. (last argument) deleted the previous argument by display width
  (wrong with wide chars).
- `Buffer::last_arg` now returns the last whitespace separated word (it used
  Unicode word boundaries, so `cat /etc/hosts` gave `hosts` and CJK text one
  char).
- Ctrl-C and Ctrl-D now always end the line on the terminal (Ctrl-C on a line
  ending with `\` added a newline to the buffer and with a completion list
  shown did not move to a new line).
- `Context::read_line` looped forever (busy) when the console reached end of
  input, it now returns an `UnexpectedEof` error.
- `FilenameCompleter`: case insensitive completion did not work, a leading
  quote (`"some fi`) dropped the last char of the word and the quote was lost
  in the completions, completing `..` and absolute paths is more consistent.
- History navigation could panic (index out of range) when a shared history
  file was reloaded with fewer entries.
- Several possible integer underflows (`grapheme_before(0)`, cursor movement,
  `is_cursor_at_end_of_line` in vi normal mode on an empty buffer).
- `GraphemeIter` returned the first grapheme for an empty range at the start
  of a non-empty buffer and could panic on an inverted range.

### History file format

Entries that contain newlines or carriage returns or start with `#` are
preceded by a `#<ml>N` line, N is the number of lines in the entry.  Older
versions of sl-liner see this line as a comment (and read a multi-line entry
as several entries, as before).  Existing history files are read as before.

### API

- `Editor::finish_line()`, `Editor::set_input_pending()`,
  `Editor::is_input_pending()`, `Editor::delete_until_keep_register()` and
  `Buffer::remove_keep_register()` were added.
- `KeyMap::overrides_key()` (default `false`) lets a keymap handle keys that
  are otherwise shared bindings (Tab, Enter, Ctrl-R...).
- `GraphemeIter` (returned by the `Buffer::range_graphemes*` methods) is now
  exported and implements `Clone`, `FusedIterator` and `size_hint`.
- `Buffer::line_widths()` and `Buffer::line_width_until()` split on `\n` like
  `Buffer::lines()` (text ending with a newline has a final empty line).
- `EmptyCompleter` is a unit struct.

### Other

- README rewritten (#17), its example is compiled as a doc test and is the
  crate documentation.
- The example no longer needs `regex`, its vi mode shows the `jk` esc sequence.
- GitHub Actions now runs fmt, clippy, docs, an MSRV check and tests on Linux,
  macOS and Windows.
- Many more tests (about 320, up from 258).

## 0.7.0 and earlier

See the git history.  This crate was forked from
[liner](https://gitlab.redox-os.org/redox-os/liner).
