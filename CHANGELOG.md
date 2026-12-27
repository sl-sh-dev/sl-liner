# Changelog

## 0.9.0

Rich line completion: a candidate can carry a description, kind, group and
icon, shown alongside the text, and the completion list is an inline menu with
a movable highlight.  **This changes the `Completer` trait and the default Tab
behavior, so downstream implementors must update** (there is no deprecated
`Vec<String>` bridge; sl-liner is version-pinned, so a breaking change is a
minor bump).

### Added

- `Candidate { text, desc, kind, group, icon }`: one completion candidate.
  `text` is inserted into the line; `desc` is a description shown in an aligned
  column; `kind` is a coarse class (`Kind`: Command, Builtin, Alias, Function,
  Keyword, Variable, File, Dir, Symlink, Option, Hostname, User, Group, Signal,
  Other); `group` is a section heading and `icon` a glyph.  Constructors
  `Candidate::new`, `Candidate::described`, and `From<String>` / `From<&str>`.
- `MenuStyle { InlineList, MenuComplete }` and `Editor::set_menu_style()`.
  `InlineList` (the default) shows an inline menu below the prompt: Tab / Down
  / Ctrl-N move the highlight forward, Shift-Tab / Up / Ctrl-P backward, Enter
  (or Right) accepts the highlighted candidate without running the line (a
  second Enter runs it), Esc / Ctrl-G closes without inserting, and typing
  narrows the list to the word before the cursor (backspace widens it again).
  A single candidate still inserts immediately.  `MenuComplete` keeps the
  previous behavior (each Tab cycles the word in place).
- `Editor::completion_menu_open()`, `move_completion()`, `accept_completion()`,
  `close_completion()` and `refilter_completion()`.
- A description renders in a left-aligned column when any candidate has one;
  the packed multi-column grid is kept for plain completions (no description,
  no icon).  `FilenameCompleter` sets `kind` (File / Dir / Symlink).

### Changed

- **Breaking:** `Completer::completions` returns `Vec<Candidate>` instead of
  `Vec<String>`.  Update every implementor (the built-ins, examples and doc
  examples are updated here).
- The default Tab behavior is now the `InlineList` menu (move the highlight,
  accept with Enter) instead of cycling the word in place on each Tab.  Set
  `MenuStyle::MenuComplete` for the old behavior.
- The highlighted completion is rendered with reverse video (which inverts the
  terminal's own colors, respecting the theme) instead of a fixed black on
  white.
- With the `InlineList` menu open, typing narrows the list to the word before
  the cursor and backspace widens it again (the menu used to close on the next
  key).  Backspacing back over everything returns the menu to the one it started
  with, and only the next backspace (or Esc / Ctrl-G) closes it; typing a space
  still closes it.  Only printable characters and Backspace filter; the other
  keys still close the menu.

### Notes

- The vi menu keys `j` / `k` / `l` are shelved (not planned).  Binding them was
  too much overloading of the menu and not really needed: Tab / arrows plus
  type-to-filter keep the hand on the home row.  In vi normal mode arrows,
  Enter and Esc / Ctrl-G still drive the menu.

## 0.8.0

Maintenance release: modernized the crate, trimmed dependencies and fixed a
number of bugs.  There are a few small API additions and some behavior changed
where it was buggy (noted below).  No public items were removed or changed
from 0.7.0 (checked with `cargo semver-checks`), but sl-console's key types
are part of the API (`KeyMap::handle_key` takes an `sl_console::event::Key`),
a crate that names them needs the same sl-console (0.11).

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
  truncates completions wider than the terminal with `>` and pages (around the
  highlighted completion, with a `[first-last of total]` status row) when it
  does not fit on the screen instead of scrolling the prompt away.
- Cycling through completions redraws once per Tab instead of three times
  (flicker).
- Cursor placement is now computed per grapheme with display widths: wide
  chars that wrap early, prompts with wide chars (the prompt width was the
  number of graphemes), lines ending exactly at the right margin (works on
  terminals with and without deferred wrap), an empty prompt (the display
  moved down a row on every key) and a long prompt (also with a wide char
  that wraps early in the prompt).  Control chars (`\x01`/`\x02` readline
  style markers in a prompt, `\r`) have no width (unicode-width 0.2 gives them
  a width of 1).
- Clearing the screen (Ctrl-L) lost the lines of a multi-line prompt before
  its last line.
- The line left on the terminal when it is done is colored by the color
  closure, it had the colors from before the last keys (the closure runs
  after a pause in typing), e.g. Enter right after typing left the last
  chars uncolored.
- The color closure (`Context::edit_line`) is called once with the whole
  buffer instead of once per line, so it can see strings and parens that span
  lines.  If it does not keep the newlines it is called for each line as
  before.  While typing (before the closure runs again) every line keeps its
  colors, only the last line did.
- A buffer taller than the terminal was drawn wrong (the cursor could not
  move above the top of the screen, so it was on the wrong row, edits went to
  rows that were not shown and every redraw added a copy of the buffer to the
  scrollback).  Now only as many rows as fit are shown (the cursor's row is
  the bottom one, or the buffer's last rows) and the whole buffer is written
  when the line is done.  A prompt with an `ESC ( B` (from `tput sgr0`) is
  drawn right in the clipped display.
- Enter while an autosuggestion was shown computed the layout with the
  autosuggestion but did not draw it, which could leave the cursor on the
  wrong row before the newline.
- Autosuggestions on multi-line buffers were colored from the wrong position
  and suggested lines after a buffer ending in a newline looked like typed
  text.
- A carriage return in the buffer (e.g. from a pasted or loaded CRLF line) is
  no longer written to the terminal, it moved the cursor and broke the
  layout.
- History search with a non-ASCII search term could panic while drawing, and
  a search started on a multi-line buffer broke the display (the newline is
  now shown escaped in the search prompt).
- `remove_codes` (prompt width) now handles all CSI final bytes, OSC
  sequences terminated with ST and escapes like `ESC ( B` (from `tput sgr0`).
- Accepting an autosuggestion whose first new char combines with the end of
  the buffer (e.g. a decomposed accent, `Cafe` + `\u{301}`) inserted the whole
  suggestion again.
- Moving between history entries overwrote the kill/yank register, and undo
  could go back to the text of the previous entry.
- Multi-line history entries were split into one entry per line when the
  history file was loaded (#24).  See the history file format below.
- Entries starting with `#` were dropped when the history file was loaded and
  an invalid UTF-8 line stopped loading the rest of the file.
- `History::commit_to_file` wrote "throwaway" items to the file and left the
  saved file size stale (causing an unneeded reload).  Reloading shared
  history or clearing it after a throwaway left a stale throwaway count, so the
  next push or commit dropped the newest real entry.
- A `#<ctx>` line in a history file with CRLF line endings kept the `\r` in
  the last context.
- A new history file (from `History::set_file_name_and_load_history` or a
  commit to a new path) was created with the default mode (usually 0644,
  readable by everyone).  It is now 0600 on Unix; an existing file keeps its
  mode.
- A `#<ml>N` line with a huge N (a corrupt or foreign history file) panicked
  with "capacity overflow" when the history was loaded, so every start of the
  program failed until the file was fixed.  N is no longer used as a
  capacity.
- Vi: a huge count (`99999999999p`, `99999999999ix<Esc>`) built an enormous
  buffer or ran for hours, the count saturated at about four billion.  Counts
  are now at most 10,000.  A counted insert (`100ix<Esc>`, `.`) was redrawn
  after every repeated key, so it took time in proportion to the count
  squared (10,000 `ox` took 19 s); it is drawn once at the end.
- Vi: an esc sequence (e.g. `jk`, `Vi::set_esc_sequence`) in pasted text left
  insert mode (#16).  `Context` now turns on bracketed paste while reading a
  line, so the terminal marks pasted text.  Until the terminal has shown it
  supports bracketed paste (by sending a paste) the sequence is only
  recognized if no more input was already waiting when the first key was
  read, after that typed keys that arrive together (a slow link) still work
  (so a paste the terminal does not mark, e.g. tmux `paste-buffer` without
  `-p`, is then taken as typed keys).
- Pasted text (with bracketed paste) is inserted as text in one step (one
  undo): a newline in it no longer enters the line (pasting several lines ran
  the first one) and a tab no longer completes.  Carriage returns become
  newlines, other control chars and trailing newlines are dropped (only the
  ESC of an escape sequence, `ESC[31m` is pasted as `[31m`).  A paste whose
  end marker is lost ends after 2 seconds without input.  A paste closes the
  completion list (Tab after it completes the pasted text).  In vi a paste
  is part of the insert that `.` and a count repeat, is never part of the
  esc sequence and ends a pending command (`d`, `r`...).
- Vi: the esc sequence with a count (`3ijk`) deleted count chars instead of
  one and repeated the first key of the sequence, its first key was part of
  what `.` repeats, and undo after it removed the wrong text (the deletion was
  not recorded).  Accepting an autosuggestion between the two keys deleted the
  last char of the suggestion, and replaying an insert with `.` or a count
  could trigger it.  It used the system clock (could panic if it went
  backwards) instead of a monotonic clock.
- Vi: on an empty continuation line Esc moved the cursor to the end of the
  previous line (and normal mode kept it on the newline), so `i` inserted on
  the previous line and `x` joined the lines.
- Vi: newlines entered during an insert were not repeated by `.` or a count.
- Vi: Ctrl-R (redo) in normal mode started a history search.  Ctrl-R is still
  history search in insert mode and continues a search in progress.
- Undo/redo used the byte length of the text as a grapheme count, so undoing
  typed non-ASCII chars removed too much.  Undo/redo now use the byte offset
  of the change, so edits that merge or split graphemes (combining accents,
  flags, ZWJ sequences typed a code point at a time) undo correctly.  Redo of
  a deletion now leaves the cursor at the deletion.
- The newline inserted by Enter on a continued line (e.g. ending in `\`) is
  recorded for undo.
- Emacs: Alt-Backspace did nothing (sl-console reports it as Backspace with
  Alt, or Alt-Ctrl-H where Backspace sends ^H), Alt-. (last argument) deleted
  the previous argument by display width (wrong with wide chars) and after
  other edits (Tab completion) deleted the wrong text.
- `Buffer::last_arg` now returns the last whitespace separated word (it used
  Unicode word boundaries, so `cat /etc/hosts` gave `hosts` and CJK text one
  char).
- Ctrl-C and Ctrl-D now always end the line on the terminal (Ctrl-C on a line
  ending with `\` added a newline to the buffer and with a completion list
  shown did not move to a new line).  Ctrl-C during a history search leaves
  the search prompt and match shown (it showed the search term as the line).
- A tab in the buffer or prompt was written as is (the terminal moved to the
  next tab stop) but counted as one column, misplacing the cursor.  Tabs are
  now displayed as 4 spaces (`\t` in the search prompt).
- Control chars in a completion (e.g. a newline in a file name) are shown as
  `?` in the completion list instead of breaking its layout.
- `Context::read_line` looped forever (busy) when the console reached end of
  input, it now returns an `UnexpectedEof` error.
- `FilenameCompleter`: case insensitive completion did not work, a leading
  quote (`"some fi`) dropped the last char of the word and the quote was lost
  in the completions, completing `..` and absolute paths is more consistent.
  Case insensitive matching applies to the last part of the path.
- `FilenameCompleter` on Windows (untested on Windows so far): a drive
  relative path (`C:foo`) completes in that drive's current directory instead
  of the working directory, a directory ends with the separator that was
  typed (`\` if none) instead of always `/`, a backslash is not taken as an
  escape (it is a separator) and completions with spaces start with a `"`
  instead of escaping the spaces, and `FilenameCompleter::new` is case
  insensitive.  The default word divider agrees on Windows: a backslash is
  not an escape (a space after a completed `subdir\` starts a new word) and
  spaces in quotes (`"` or `'`) are part of a word (Tab after `"Some Dir\`
  continues the completion).
- Words (completion, Ctrl-W, Alt-f/Alt-b, `divide_words_by_space`) are
  separated by any whitespace, newlines and tabs were part of a word: Tab on
  the second line of a buffer completed `x\npri` (and could delete the
  newline), completion at the end of a line other than the last never worked
  and Ctrl-W at the start of a line joined it to the previous line.  A
  backslash only escapes a space.
- The default newline rule also continues a line ending with a backslash
  followed by tabs.
- History navigation could panic (index out of range) when a shared history
  file was reloaded with fewer entries.
- Several possible integer underflows (`grapheme_before(0)`, cursor movement,
  `is_cursor_at_end_of_line` in vi normal mode on an empty buffer).
- `GraphemeIter` returned the first grapheme for an empty range at the start
  of a non-empty buffer and could panic on an inverted range.

### Multi-line editing

Commands now work on the line the cursor is on in a buffer with newlines
(single line buffers work as before):

- Ctrl-A, Ctrl-E, Home and End go to the start or end of the line, Ctrl-K and
  Ctrl-U delete to the end or start of the line (at the end or start of a
  line they delete the newline, joining the lines).
- Up, Down, Ctrl-P, Ctrl-N and vi `j`/`k` move to the previous or next line
  (same display column), on the first or last line they move in history as
  before.
- Enter evaluates the whole buffer if the editor rules say so (wherever the
  cursor is), otherwise it inserts the newline at the cursor (was always at
  the end of the buffer).  In vi normal mode it still adds a line to the end.
  Alt-Enter always inserts a newline at the cursor.
- Vi: `0`, `^` (first non-blank), `$`, `I` (first non-blank), `A`, `D`, `C`,
  `dd`, `cc`, `yy`, `h`, `l`, `x`, `s`, `r`, `~` and `f`/`t`/`F`/`T` work in
  the line, the cursor does not rest on a newline in normal mode.  `dd`/`yy`
  then `p`/`P` put the line on a line of its own.  Added `o`, `O` and `J`
  (with counts, `3J` is undone in one step).  Enter while a command is
  pending (`d`, `f`...) ends it, `r` Enter splits the line (Alt-Enter
  too).
- Up on the first line (Down on the last) with no history entry to move to
  keeps the cursor and the edits of a history entry.
- Vi: `.` did not repeat `dd` or `cc` (it repeated the command before) and
  `.` after `C` stayed in insert mode.  `dw`, `cw` and `yw` on the last word
  of a line included the newline (joining the lines), `df`/`dt` with a char
  that is not found deleted the char under the cursor.  An aborted `c`
  (`c<Esc>`) left its undo group open (the next undo removed only part of
  the insert before it) and cleared what `.` repeats.
- Vi, found by comparing with Neovim (see `src/test_vim.rs`):
  - `r` and `~` put the replaced char in the register (`p` pasted it).
  - A count was kept after `~` and `.` (`2.` then `s` replaced two chars),
    and `0` after a count was a digit (`2d0`, `.` after `d0` stayed pending).
  - `.` did not repeat `c` or `d` with a text object (`ciw`, `daw`, `ca(`),
    it repeated `p`/`P` (now it does), and a yank, `J` on the last line or
    `~` on an empty line replaced what it repeats.
  - `iw`/`aw` on whitespace took the words around it, `aw` on a word with no
    whitespace after it did not take the whitespace before it (vim, not the
    indent), and took the newline after it; a count past the end of the
    line is aborted.
  - `i(`/`a(` (and the other blocks) when the cursor is not in one use the
    next one after the cursor, like vim 9.1.
  - An operator with an exclusive motion that ends at the start of a line
    (`db`, `cB` to the line above) did not stop at the end of the line
    before it (or work on the lines when it starts in the indent), and a
    delete over lines from the indent to the end of a line is of the lines
    (vim's rules).
  - `dw` on an empty line deletes the line, `w`/`b`/`W`/`B` stop on empty
    lines (an empty line is a word), and `b` for an operator at the start of
    the buffer aborts it.
  - `j`/`k` keep the column across shorter lines (and after `$`, the end of
    the lines) until another command, also Up and Down in emacs mode, and
    a count on them moved one line.
  - `;` after `t` stayed in front of the same char.
  - `x` or `D` after `yy` of the same text put a line, a yank that did
    nothing replaced the register, and `dd` after all the lines were
    deleted replaced it (one empty line is still a line, as in vim).
  - Word motions and objects use vim's word classes: CJK ideographs,
    hiragana, katakana, hangul and emoji are words of their own, and a char
    with combining marks is a keyword char (`ViKeywordRule`'s default
    and `AlphanumericAndVariableKeywordRule` look at the first char of
    the grapheme).
    - Tab after `f`, `t`, `F`, `T` or `r` is the tab char (it started
    completion).
  - `S` (the same as `cc`) was missing.
  - The column Up and Down keep (vi `j`/`k` and insert mode, emacs) was
    lost in vi insert mode and with a count with `0` (`10j`), kept after
    `h`/`l` (emacs Left/Right) that moved and back or a text object that
    failed, and could be used in another history entry.
  - `.` with a count of a change that left the same text, and `dd` on a
    new line after all the lines of the one before were deleted, did not
    work as in vim.
  - `^` on a blank line went past its last char, `p` on an empty line put
    the text on the next line, a put of text with newlines leaves the
    cursor at its start, the line of `dd` was lost from the register after
    an operator that failed or deleted nothing, and `x`, `D` or `dd` with
    nothing to delete was a change for undo.
  - `.` with a count that did nothing (`3.` with too few chars) replaced the
    count of the change, `d2a(` used the next block, and `da(` over lines
    from the indent did not delete the lines.

### History file format

Entries that contain newlines or carriage returns or start with `#` are
preceded by a `#<ml>N` line, N is the number of lines in the entry.  Older
versions of sl-liner see this line as a comment (and read a multi-line entry
as several entries, as before).  Existing history files are read as before.

### API

- `Editor::finish_line()`, `Editor::set_input_pending()`,
  `Editor::is_input_pending()`, `Editor::delete_until_keep_register()` and
  `Buffer::remove_keep_register()` were added.
- `Editor::hold_display()`: a keymap repeating a command holds the display
  and it is drawn once when released.
- For programs with their own input loop that draw around the editor (a status
  line below it, output above it while typing): `Editor::set_reserved_rows()`,
  `Editor::screen_layout()` (a `ScreenLayout`) and `Editor::erase_display()`.
  Nothing changes for programs that do not use them, `Context` does not.
- `Context::set_bracketed_paste()` (on by default) and
  `Editor::insert_pasted()`.
- `KeyMap::before_newline()` and `KeyMap::after_newline()` (default do
  nothing), called before Enter is handled and when it inserted a newline.
- `KeyMap::handle_paste()`, `Context` calls it to insert pasted text.
- `KeyMap::overrides_key()` (default `false`) lets a keymap handle keys that
  are otherwise shared bindings (Tab, Enter, Ctrl-R...).
- `Editor::is_searching()` (incremental history search in progress).
- `GraphemeIter` (returned by the `Buffer::range_graphemes*` methods) is now
  exported and implements `Clone`, `FusedIterator` and `size_hint`.
- `Buffer::line_widths()` and `Buffer::line_width_until()` split on `\n` like
  `Buffer::lines()` (text ending with a newline has a final empty line) and
  give control chars no width.
- `Buffer::append_buffer()` appends the rest of the other buffer by bytes when
  it starts with this buffer, `Buffer::copy_buffer()` keeps the register.
- `EmptyCompleter` is a unit struct.
- `Editor::move_cursor_to_start_of_line()`, `move_cursor_to_end_of_line()`,
  `move_up()` and `move_down()` work on the current line of a multi-line
  buffer.  Added `Editor::line_start()`, `line_end()`,
  `move_cursor_to_first_non_blank()`, `move_cursor_to_start_of_buffer()`,
  `move_cursor_to_end_of_buffer()`, `line_start_of()`, `line_end_of()`,
  `delete_to_start_of_line()`,
  `delete_to_end_of_line()`, `kill_line()`, `backward_kill_line()`,
  `insert_newline()` and `Buffer::register()`.

### Other

- README rewritten (#17), its example is compiled as a doc test and is the
  crate documentation.
- The example no longer needs `regex`, its vi mode shows the `jk` esc sequence.
- GitHub Actions now runs fmt, clippy, docs, an MSRV check and tests on Linux,
  macOS and Windows.
- Many more tests (about 480, up from 258), including the input loop of
  `Context` (scripted keys, pastes and timeouts), and a differential test
  of the vi keymap against Neovim (random commands on random multi-line
  buffers with non-ASCII text and tabs, `cargo test --lib vi_matches_nvim
  -- --ignored`, needs `nvim`).

## 0.7.0 and earlier

See the git history.  This crate was forked from
[liner](https://gitlab.redox-os.org/redox-os/liner).
