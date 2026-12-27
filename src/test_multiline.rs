//! Multi-line editing tests (buffers with newlines).
use crate::{
    BasicCompleter, Candidate, Completer, DefaultEditorRules, Editor, History, KeyMap, Prompt,
    keymap,
};
use sl_console::event::{Key, KeyCode, KeyMod};

struct NoComp;
impl Completer for NoComp {
    fn completions(&mut self, _start: &str) -> Vec<Candidate> {
        vec![]
    }
}

fn k(c: char) -> Key {
    Key::new(KeyCode::Char(c))
}
fn ctrl(c: char) -> Key {
    Key::new_mod(KeyCode::Char(c), KeyMod::Ctrl)
}
fn alt(c: char) -> Key {
    Key::new_mod(KeyCode::Char(c), KeyMod::Alt)
}
fn esc() -> Key {
    Key::new(KeyCode::Esc)
}
fn enter() -> Key {
    Key::new(KeyCode::Char('\n'))
}

/// Feed keys, returns true if the line is done.
fn keys<M: KeyMap>(m: &mut M, ed: &mut Editor, ks: &[Key]) -> bool {
    for kk in ks {
        if m.handle_key(*kk, ed, &mut NoComp).unwrap() {
            return true;
        }
    }
    false
}

/// Type the chars of s.
fn typ<M: KeyMap>(m: &mut M, ed: &mut Editor, s: &str) -> bool {
    let ks: Vec<Key> = s.chars().map(k).collect();
    keys(m, ed, &ks)
}

/// Make an editor (prompt "$ ") named $ed with history items $hist.
macro_rules! editor {
    ($ed:ident, $hist:expr) => {
        let mut out = Vec::new();
        let mut history = History::new();
        for h in $hist {
            history.push(h).unwrap();
        }
        let mut sbuf = String::new();
        let rules = DefaultEditorRules::default();
        #[allow(unused_mut)]
        let mut $ed = Editor::new(
            &mut out,
            Prompt::from("$ "),
            None,
            &mut history,
            &mut sbuf,
            &rules,
        )
        .unwrap();
    };
}

const NO_HISTORY: [&str; 0] = [];

fn state(ed: &Editor) -> (String, usize) {
    (ed.current_buffer().to_string(), ed.cursor())
}

#[test]
fn ctrl_w_at_line_start() {
    // Used to join the lines (the newline was part of the word).
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Emacs::new();
    ed.insert_str_after_cursor("(if x\ny").unwrap();
    keys(&mut m, &mut ed, &[ctrl('w')]);
    assert_eq!(state(&ed), ("(if x\n".to_string(), 6));
}

#[test]
fn complete_word_on_second_line() {
    editor!(ed, NO_HISTORY);
    let mut c = BasicCompleter::new(vec!["println"]);
    ed.insert_str_after_cursor("(if x\npri").unwrap();
    ed.complete(&mut c).unwrap();
    assert_eq!(ed.current_buffer().to_string(), "(if x\nprintln");
}

#[test]
fn complete_word_gets_word_only() {
    // The completer used to get "x\npri" (and the replacement deleted the
    // newline and x).
    struct One(Vec<String>);
    impl Completer for One {
        fn completions(&mut self, start: &str) -> Vec<Candidate> {
            self.0.push(start.to_string());
            vec!["println".into()]
        }
    }
    editor!(ed, NO_HISTORY);
    let mut c = One(vec![]);
    ed.insert_str_after_cursor("(if x\npri").unwrap();
    ed.complete(&mut c).unwrap();
    assert_eq!(c.0, vec!["pri"]);
    assert_eq!(ed.current_buffer().to_string(), "(if x\nprintln");
}

#[test]
fn complete_end_of_first_line() {
    editor!(ed, NO_HISTORY);
    let mut c = BasicCompleter::new(vec!["println"]);
    ed.insert_str_after_cursor("x pri\n  y").unwrap();
    ed.move_cursor_to(5).unwrap();
    ed.complete(&mut c).unwrap();
    assert_eq!(state(&ed), ("x println\n  y".to_string(), 9));
}

#[test]
fn alt_f_b_across_newline() {
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Emacs::new();
    ed.insert_str_after_cursor("ab\ncd ef").unwrap();
    ed.move_cursor_to(0).unwrap();
    keys(&mut m, &mut ed, &[alt('f')]);
    assert_eq!(ed.cursor(), 2);
    ed.move_cursor_to(8).unwrap();
    keys(&mut m, &mut ed, &[alt('b'), alt('b')]);
    assert_eq!(ed.cursor(), 3);
}

#[test]
fn words_split_on_whitespace() {
    // Unix rules (a backslash escapes a space).
    let words = |s| crate::editor_rules::divide_words(&crate::Buffer::from(s), false);
    assert_eq!(words("a\nb\tc d"), vec![(0, 1), (2, 3), (4, 5), (6, 7)]);
    // An escaped space is part of the word, an escaped newline is not.
    assert_eq!(words("Some\\ Dir x"), vec![(0, 9), (10, 11)]);
    assert_eq!(words("a \\\nb"), vec![(0, 1), (2, 3), (4, 5)]);
    // An escaped backslash does not escape the space.
    assert_eq!(words("a\\\\ b"), vec![(0, 3), (4, 5)]);
    assert_eq!(words("\\ x"), vec![(0, 3)]);
}

#[test]
fn backslash_then_tab_continues() {
    let eval = |s| crate::last_non_ws_char_was_not_backslash(&crate::Buffer::from(s));
    assert!(!eval("a \\"));
    assert!(!eval("a \\ "));
    assert!(!eval("a \\\t"));
    // The empty line after a continued line ends it.
    assert!(eval("a \\\n"));
    assert!(eval("a"));
}

#[test]
fn finish_line_vi_normal_trailing_newline() {
    // The cursor used to be one row up when the final newline was written.
    let mut out = Vec::new();
    {
        let mut history = History::new();
        let mut sbuf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut out,
            Prompt::from("$ "),
            None,
            &mut history,
            &mut sbuf,
            &rules,
        )
        .unwrap();
        let mut m = keymap::Vi::new();
        m.init(&mut ed);
        typ(&mut m, &mut ed, "abc \\");
        keys(&mut m, &mut ed, &[enter(), esc()]);
        assert!(keys(&mut m, &mut ed, &[enter()]));
    }
    let s = String::from_utf8_lossy(&out).into_owned();
    let last = &s[s.rfind("\x1B[J").unwrap()..];
    // Ends on the empty second line (not moved back up to the first).
    assert!(!last.contains("\x1B[1A"), "{:?}", last);
}

#[test]
fn vi_esc_on_empty_continuation_line() {
    // Esc at the start of a line does not move to the previous line (i then
    // inserted there).
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Vi::new();
    m.init(&mut ed);
    typ(&mut m, &mut ed, "abc \\");
    keys(&mut m, &mut ed, &[enter(), esc()]);
    assert_eq!(ed.cursor(), 6);
    keys(&mut m, &mut ed, &[k('i')]);
    typ(&mut m, &mut ed, "x");
    assert_eq!(ed.current_buffer().to_string(), "abc \\\nx");
}

#[test]
fn vi_normal_enter_cursor_on_newline() {
    // Enter in normal mode, the cursor is on the new empty line (not on the
    // newline at the end of the previous one).
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Vi::new();
    m.init(&mut ed);
    typ(&mut m, &mut ed, "abc \\");
    keys(&mut m, &mut ed, &[esc(), enter()]);
    ed.display_term().unwrap();
    assert_eq!(ed.cursor(), 6);
    keys(&mut m, &mut ed, &[k('i')]);
    typ(&mut m, &mut ed, "x");
    assert_eq!(ed.current_buffer().to_string(), "abc \\\nx");
}

#[test]
fn vi_dot_repeat_keeps_newline() {
    // Enter during an insert is part of what . repeats.
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Vi::new();
    m.init(&mut ed);
    typ(&mut m, &mut ed, "a \\");
    keys(&mut m, &mut ed, &[enter()]);
    typ(&mut m, &mut ed, "b");
    // $ is on the last b, . inserts before it (with the newline).
    keys(&mut m, &mut ed, &[esc(), k('$'), k('.')]);
    assert_eq!(ed.current_buffer().to_string(), "a \\\na \\\nbb");
}

#[test]
fn vi_count_insert_keeps_newline() {
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Vi::new();
    m.init(&mut ed);
    keys(&mut m, &mut ed, &[esc(), k('2'), k('i')]);
    typ(&mut m, &mut ed, "x \\");
    keys(&mut m, &mut ed, &[enter(), esc()]);
    assert_eq!(ed.current_buffer().to_string(), "x \\\nx \\\n");
}

/// A small terminal emulator (deferred wrap, scrolls at the bottom, cursor
/// movement stops at the edges) for the sequences sl-liner writes.
struct Screen {
    w: usize,
    h: usize,
    grid: Vec<Vec<char>>,
    r: usize,
    c: usize,
    pending: bool,
}

impl Screen {
    fn new(w: usize, h: usize) -> Self {
        Screen {
            w,
            h,
            grid: vec![vec![' '; w]; h],
            r: 0,
            c: 0,
            pending: false,
        }
    }

    fn lf(&mut self) {
        if self.r + 1 == self.h {
            self.grid.remove(0);
            self.grid.push(vec![' '; self.w]);
        } else {
            self.r += 1;
        }
    }

    fn feed(&mut self, s: &str) {
        let mut chars = s.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '\r' => {
                    self.c = 0;
                    self.pending = false;
                }
                '\n' => {
                    self.lf();
                    self.pending = false;
                }
                '\x1B' => {
                    if chars.peek() != Some(&'[') {
                        chars.next();
                        continue;
                    }
                    chars.next();
                    let mut params = String::new();
                    let mut fin = ' ';
                    for c in chars.by_ref() {
                        if ('\x40'..='\x7E').contains(&c) {
                            fin = c;
                            break;
                        }
                        params.push(c);
                    }
                    let n = params.parse::<usize>().unwrap_or(1).max(1);
                    match fin {
                        'A' => {
                            self.r = self.r.saturating_sub(n);
                            self.pending = false;
                        }
                        'C' => {
                            self.c = (self.c + n).min(self.w - 1);
                            self.pending = false;
                        }
                        'J' if params.is_empty() => {
                            for c in self.c..self.w {
                                self.grid[self.r][c] = ' ';
                            }
                            for r in self.r + 1..self.h {
                                self.grid[r] = vec![' '; self.w];
                            }
                        }
                        _ => {}
                    }
                }
                c if c.is_control() => {}
                c => {
                    if self.pending {
                        self.c = 0;
                        self.lf();
                        self.pending = false;
                    }
                    self.grid[self.r][self.c] = c;
                    if self.c + 1 == self.w {
                        self.pending = true;
                    } else {
                        self.c += 1;
                    }
                }
            }
        }
    }

    fn row(&self, r: usize) -> String {
        self.grid[r]
            .iter()
            .collect::<String>()
            .trim_end()
            .to_string()
    }
}

/// Rows of prompt "$ " and ASCII text (continuation lines indented by the
/// prompt) on a w column terminal and the cursor (row, col) before idx.
fn layout(text: &str, idx: usize, w: usize) -> (Vec<String>, (usize, usize)) {
    let mut rows = vec![String::from("$ ")];
    let mut cursor = None;
    for (i, ch) in text.chars().chain(std::iter::once('\0')).enumerate() {
        if rows.last().unwrap().len() == w && ch != '\n' {
            rows.push(String::new());
        }
        if i == idx {
            cursor = Some((rows.len() - 1, rows.last().unwrap().len()));
        }
        match ch {
            '\0' => {}
            '\n' => rows.push(String::from("  ")),
            c => rows.last_mut().unwrap().push(c),
        }
    }
    let rows = rows.into_iter().map(|r| r.trim_end().to_string()).collect();
    (rows, cursor.unwrap())
}

#[test]
fn tall_buffer_display() {
    // A buffer taller than the terminal shows the rows around the cursor (the
    // cursor was on the wrong row and redraws went into the scrollback).
    let (w, h) = (20, 6);
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(Some((w, h))));
    let out = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    struct Shared(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);
    impl std::io::Write for Shared {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut shared = Shared(out.clone());
    let mut history = History::new();
    let mut sbuf = String::new();
    let rules = DefaultEditorRules::default();
    let mut screen = Screen::new(w, h);
    let mut ed = Editor::new(
        &mut shared,
        Prompt::from("$ "),
        None,
        &mut history,
        &mut sbuf,
        &rules,
    )
    .unwrap();
    let mut consumed = 0;
    let mut check = |ed: &mut Editor, what: &str| {
        let data = out.borrow()[consumed..].to_vec();
        consumed += data.len();
        screen.feed(&String::from_utf8(data).unwrap());
        let text = ed.current_buffer().to_string();
        let (rows, (crow, ccol)) = layout(&text, ed.cursor(), w);
        assert_eq!(
            (screen.c, screen.row(screen.r)),
            (ccol, rows[crow].clone()),
            "{what}"
        );
        // The rows below the cursor on the screen are the next rows.
        for d in 1..h - screen.r {
            let expected = rows.get(crow + d).cloned().unwrap_or_default();
            let shown = screen.row(screen.r + d);
            assert!(
                shown == expected || shown.is_empty(),
                "{what}: row +{d} {shown:?}"
            );
        }
    };
    let text: String = (0..12)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    ed.insert_pasted(&text).unwrap();
    check(&mut ed, "paste");
    ed.move_cursor_to(0).unwrap();
    check(&mut ed, "start");
    ed.insert_str_after_cursor("X").unwrap();
    check(&mut ed, "insert at start");
    for idx in [30, 7, 55, 0, 69, 40] {
        ed.move_cursor_to(idx).unwrap();
        check(&mut ed, &format!("move to {idx}"));
    }
    // A long line that wraps in the middle.
    ed.move_cursor_to(20).unwrap();
    ed.insert_str_after_cursor(&"y".repeat(45)).unwrap();
    check(&mut ed, "long line");
    ed.move_cursor_to(0).unwrap();
    check(&mut ed, "start again");
    ed.move_cursor_to(ed.current_buffer().num_graphemes())
        .unwrap();
    check(&mut ed, "end");
    // Random edits and moves (a fixed LCG).
    let mut seed = 12345_u64;
    let mut rand = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n.max(1)
    };
    for step in 0..400 {
        let len = ed.current_buffer().num_graphemes();
        match rand(6) {
            0 => ed.insert_str_after_cursor("\n").unwrap(),
            1 => ed.insert_str_after_cursor(&"z".repeat(rand(25))).unwrap(),
            2 => ed.delete_before_cursor().unwrap(),
            3 if len > 200 => {
                ed.move_cursor_to(0).unwrap();
                ed.current_buffer_mut().truncate(100);
                ed.display_term().unwrap();
            }
            _ => ed.move_cursor_to(rand(len + 1)).unwrap(),
        }
        check(&mut ed, &format!("random step {step}"));
    }
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(None));
}

#[test]
fn color_closure_sees_whole_buffer() {
    use crate::terminal::{Metrics, Terminal};
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen2 = seen.clone();
    // Colors the text inside parens (needs to see the whole buffer).
    let closure: crate::ColorClosure = Box::new(move |s: &str| {
        seen2.borrow_mut().push(s.to_string());
        s.replace('(', "<").replace(')', ">")
    });
    let mut out = Vec::new();
    let mut sbuf = String::new();
    let mut term = Terminal::new(Some(closure), &mut sbuf, &mut out);
    let text = "(defn \"a\nb\"\n  x)";
    let buf = crate::Buffer::from(text);
    let m = Metrics::from_text("$ ", text, 0, 80);
    term.show_lines(&buf, None, m, false).unwrap();
    term.display(m, 0).unwrap();
    // One call with all of the text.
    assert_eq!(*seen.borrow(), vec![text.to_string()]);
    let s = String::from_utf8(out).unwrap();
    assert!(s.contains("<defn \"a"), "{s:?}");
    assert!(s.contains("  x>"), "{s:?}");

    // While typing (closure not used) each line keeps its colors.
    let mut out = Vec::new();
    let mut sbuf = String::new();
    let seen3 = seen.clone();
    let closure: crate::ColorClosure = Box::new(move |s: &str| {
        seen3.borrow_mut().push(s.to_string());
        // Loses the newlines.
        format!("[{}]", s.replace('\n', ""))
    });
    let mut term = Terminal::new(Some(closure), &mut sbuf, &mut out);
    let draw = |term: &mut Terminal, text: &str| {
        let buf = crate::Buffer::from(text);
        let m = Metrics::from_text("$ ", text, 0, 80);
        term.show_lines(&buf, None, m, false).unwrap();
        term.display(m, 0).unwrap();
    };
    // The closure changes the number of lines: called per line.
    seen.borrow_mut().clear();
    draw(&mut term, "ab\ncd");
    assert_eq!(*seen.borrow(), vec!["ab\ncd", "ab", "cd"]);
    term.use_closure(false);
    draw(&mut term, "ab\ncde\nf");
    assert_eq!(seen.borrow().len(), 3);
    drop(term);
    let s = String::from_utf8(out).unwrap();
    let last = s.rsplit("\x1B[J").next().unwrap();
    assert!(last.contains("[ab]\r\n"), "{last:?}");
    assert!(last.contains("[cd]e\r\n"), "{last:?}");
}

fn key(code: KeyCode) -> Key {
    Key::new(code)
}

#[test]
fn emacs_line_start_end() {
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Emacs::new();
    ed.insert_str_after_cursor("abc\ndefg\nhi").unwrap();
    keys(&mut m, &mut ed, &[ctrl('a')]);
    assert_eq!(ed.cursor(), 9);
    keys(&mut m, &mut ed, &[ctrl('e')]);
    assert_eq!(ed.cursor(), 11);
    keys(&mut m, &mut ed, &[ctrl('p'), ctrl('a')]);
    assert_eq!(ed.cursor(), 4);
    keys(&mut m, &mut ed, &[key(KeyCode::End)]);
    assert_eq!(ed.cursor(), 8);
    keys(&mut m, &mut ed, &[key(KeyCode::Home)]);
    assert_eq!(ed.cursor(), 4);
}

#[test]
fn emacs_up_down_lines_then_history() {
    editor!(ed, ["abc\ndefXYZ"]);
    let mut m = keymap::Emacs::new();
    ed.insert_str_after_cursor("abc\ndef").unwrap();
    // Up keeps the column.
    keys(&mut m, &mut ed, &[ctrl('b'), key(KeyCode::Up)]);
    assert_eq!(state(&ed), ("abc\ndef".into(), 2));
    // Down to the same column.
    keys(&mut m, &mut ed, &[key(KeyCode::Down)]);
    assert_eq!(state(&ed), ("abc\ndef".into(), 6));
    // Down on the last line: no newer history, unchanged.
    keys(&mut m, &mut ed, &[ctrl('n')]);
    assert_eq!(ed.current_buffer().to_string(), "abc\ndef");
    // Up on the first line goes to history.
    keys(&mut m, &mut ed, &[ctrl('p'), ctrl('p')]);
    assert_eq!(state(&ed), ("abc\ndefXYZ".into(), 10));
    // Up in the history item moves a line, Down back to its last line (the
    // column it was at, past the end of the shorter line) and then to the
    // new buffer.
    keys(&mut m, &mut ed, &[ctrl('p')]);
    assert_eq!(state(&ed), ("abc\ndefXYZ".into(), 3));
    keys(&mut m, &mut ed, &[ctrl('n')]);
    assert_eq!(state(&ed), ("abc\ndefXYZ".into(), 10));
    keys(&mut m, &mut ed, &[ctrl('n')]);
    assert_eq!(state(&ed), ("abc\ndef".into(), 7));
}

#[test]
fn up_down_column_by_width() {
    // The column is the display column (a wide char is two).
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Emacs::new();
    ed.insert_str_after_cursor("漢字x\nabcdef").unwrap();
    // Col 3 is in the middle of 字, stop before it.
    ed.move_cursor_to(7).unwrap();
    keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
    assert_eq!(ed.cursor(), 1);
    ed.move_cursor_to(8).unwrap();
    keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
    assert_eq!(ed.cursor(), 2);
}

#[test]
fn emacs_kill_line() {
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Emacs::new();
    ed.insert_str_after_cursor("abc\ndef\nghi").unwrap();
    ed.move_cursor_to(5).unwrap();
    keys(&mut m, &mut ed, &[ctrl('k')]);
    assert_eq!(state(&ed), ("abc\nd\nghi".into(), 5));
    // At the end of the line kill the newline.
    keys(&mut m, &mut ed, &[ctrl('k')]);
    assert_eq!(state(&ed), ("abc\ndghi".into(), 5));
    keys(&mut m, &mut ed, &[ctrl('u')]);
    assert_eq!(state(&ed), ("abc\nghi".into(), 4));
    // At the start of the line kill the newline before it.
    keys(&mut m, &mut ed, &[ctrl('u')]);
    assert_eq!(state(&ed), ("abcghi".into(), 3));
}

#[test]
fn emacs_enter_mid_buffer() {
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Emacs::new();
    typ(&mut m, &mut ed, "a b \\");
    keys(&mut m, &mut ed, &[ctrl('a'), ctrl('f'), ctrl('f')]);
    // Not complete (ends with \), newline at the cursor.
    assert!(!keys(&mut m, &mut ed, &[enter()]));
    assert_eq!(state(&ed), ("a \nb \\".into(), 3));
    // Complete, Enter anywhere submits all of it.
    keys(
        &mut m,
        &mut ed,
        &[ctrl('e'), key(KeyCode::Backspace), ctrl('p')],
    );
    assert!(keys(&mut m, &mut ed, &[enter()]));
    assert_eq!(ed.current_buffer().to_string(), "a \nb ");
}

#[test]
fn alt_enter_inserts_newline() {
    for vi in [false, true] {
        editor!(ed, NO_HISTORY);
        let mut emacs = keymap::Emacs::new();
        let mut vim = keymap::Vi::new();
        let m: &mut dyn FnMut(&mut Editor, &[Key]) -> bool = if vi {
            vim.init(&mut ed);
            &mut |ed, ks| keys(&mut vim, ed, ks)
        } else {
            &mut |ed, ks| keys(&mut emacs, ed, ks)
        };
        for c in "abc".chars() {
            m(&mut ed, &[k(c)]);
        }
        assert!(!m(&mut ed, &[key(KeyCode::Left), alt('\n')]));
        assert_eq!(state(&ed), ("ab\nc".into(), 3), "vi: {vi}");
        assert!(m(&mut ed, &[enter()]), "vi: {vi}");
    }
}

/// A vi editor in normal mode with text, cursor at pos.
macro_rules! vi_normal {
    ($ed:ident, $m:ident, $text:expr, $pos:expr) => {
        editor!($ed, NO_HISTORY);
        let mut $m = keymap::Vi::new();
        $m.init(&mut $ed);
        $ed.insert_str_after_cursor($text).unwrap();
        keys(&mut $m, &mut $ed, &[esc()]);
        $ed.move_cursor_to($pos).unwrap();
    };
}

#[test]
fn vi_line_motions() {
    vi_normal!(ed, m, "abc\n  def\nghi", 12);
    typ(&mut m, &mut ed, "0");
    assert_eq!(ed.cursor(), 10);
    typ(&mut m, &mut ed, "k");
    assert_eq!(ed.cursor(), 4);
    typ(&mut m, &mut ed, "^");
    assert_eq!(ed.cursor(), 6);
    typ(&mut m, &mut ed, "$");
    assert_eq!(ed.cursor(), 8);
    // Col 4 is past the end of ghi, on its last char.
    typ(&mut m, &mut ed, "j");
    assert_eq!(ed.cursor(), 12);
    typ(&mut m, &mut ed, "kk");
    assert_eq!(ed.cursor(), 2);
    // l and x stop at the end of the line.
    typ(&mut m, &mut ed, "l");
    assert_eq!(ed.cursor(), 2);
    typ(&mut m, &mut ed, "h5x");
    assert_eq!(state(&ed), ("a\n  def\nghi".into(), 0));
    // f does not look past the line.
    typ(&mut m, &mut ed, "fd");
    assert_eq!(ed.cursor(), 0);
}

#[test]
fn vi_line_edits() {
    vi_normal!(ed, m, "abc\n  def\nghi", 7);
    typ(&mut m, &mut ed, "D");
    assert_eq!(state(&ed), ("abc\n  d\nghi".into(), 6));
    typ(&mut m, &mut ed, "Cx");
    keys(&mut m, &mut ed, &[esc()]);
    assert_eq!(ed.current_buffer().to_string(), "abc\n  x\nghi");
    typ(&mut m, &mut ed, "A!");
    keys(&mut m, &mut ed, &[esc()]);
    typ(&mut m, &mut ed, "I-");
    keys(&mut m, &mut ed, &[esc()]);
    assert_eq!(ed.current_buffer().to_string(), "abc\n  -x!\nghi");
    // cc keeps the line.
    typ(&mut m, &mut ed, "ccy");
    keys(&mut m, &mut ed, &[esc()]);
    assert_eq!(ed.current_buffer().to_string(), "abc\ny\nghi");
    // dd deletes the line, p puts it below the line.
    typ(&mut m, &mut ed, "dd");
    assert_eq!(state(&ed), ("abc\nghi".into(), 4));
    typ(&mut m, &mut ed, "p");
    assert_eq!(state(&ed), ("abc\nghi\ny".into(), 8));
    // yy and P above.
    typ(&mut m, &mut ed, "kyyP");
    assert_eq!(state(&ed), ("abc\nghi\nghi\ny".into(), 4));
    // dd on the last line deletes the newline before it.
    typ(&mut m, &mut ed, "jjdd");
    assert_eq!(state(&ed), ("abc\nghi\nghi".into(), 8));
    // A yank in the line is not linewise.
    typ(&mut m, &mut ed, "0ywP");
    assert_eq!(ed.current_buffer().to_string(), "abc\nghi\nghighi");
    typ(&mut m, &mut ed, "u");
    assert_eq!(ed.current_buffer().to_string(), "abc\nghi\nghi");
}

#[test]
fn vi_open_and_join() {
    vi_normal!(ed, m, "abc\ndef", 6);
    typ(&mut m, &mut ed, "ox");
    keys(&mut m, &mut ed, &[esc()]);
    assert_eq!(ed.current_buffer().to_string(), "abc\ndef\nx");
    typ(&mut m, &mut ed, "kOy");
    keys(&mut m, &mut ed, &[esc()]);
    assert_eq!(state(&ed), ("abc\ny\ndef\nx".into(), 4));
    typ(&mut m, &mut ed, "J");
    assert_eq!(state(&ed), ("abc\ny def\nx".into(), 5));
    typ(&mut m, &mut ed, "k3J");
    assert_eq!(ed.current_buffer().to_string(), "abc y def x");
    // undo all of the joins
    typ(&mut m, &mut ed, "u");
    assert_eq!(ed.current_buffer().to_string(), "abc\ny def\nx");
}

#[test]
fn vi_open_repeat() {
    vi_normal!(ed, m, "abc", 2);
    typ(&mut m, &mut ed, "ox");
    keys(&mut m, &mut ed, &[esc()]);
    // o is repeated with its newline.
    typ(&mut m, &mut ed, ".");
    assert_eq!(ed.current_buffer().to_string(), "abc\nx\nx");
    typ(&mut m, &mut ed, "kkO");
    keys(&mut m, &mut ed, &[esc()]);
    assert_eq!(ed.current_buffer().to_string(), "\nabc\nx\nx");
}

#[test]
fn vi_insert_enter_mid_buffer() {
    vi_normal!(ed, m, "a b \\", 2);
    typ(&mut m, &mut ed, "i");
    assert!(!keys(&mut m, &mut ed, &[enter()]));
    assert_eq!(state(&ed), ("a \nb \\".into(), 3));
}

#[test]
fn vi_append_on_empty_line() {
    vi_normal!(ed, m, "abc\n\ndef", 4);
    typ(&mut m, &mut ed, "ax");
    assert_eq!(ed.current_buffer().to_string(), "abc\nx\ndef");
}

#[test]
fn vi_put_after_other_yank_is_not_linewise() {
    // ye yanks the same text as the yy line, not put as a line.
    vi_normal!(ed, m, "abc\nx", 0);
    typ(&mut m, &mut ed, "yyyeP");
    assert_eq!(ed.current_buffer().to_string(), "abcabc\nx");
}

// Multi-line vi fixes from review.
mod vi_lines {
    use super::*;

    #[test]
    fn r01_esc_after_crlf_does_not_move_up() {
        vi_normal!(ed, m, "ab\r\ncd", 3);
        typ(&mut m, &mut ed, "i");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.cursor(), 3);
    }

    #[test]
    fn r02_undo_3j_restores_all() {
        vi_normal!(ed, m, "a\nb\nc", 0);
        typ(&mut m, &mut ed, "3J");
        assert_eq!(ed.current_buffer().to_string(), "a b c");
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "a\nb\nc");
    }

    #[test]
    fn r03_count_o_opens_lines() {
        vi_normal!(ed, m, "abc", 0);
        typ(&mut m, &mut ed, "3ox");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "abc\nx\nx\nx");
    }

    #[test]
    fn r04_dd_dot_repeats() {
        vi_normal!(ed, m, "a\nb\nc", 0);
        typ(&mut m, &mut ed, "dd");
        assert_eq!(ed.current_buffer().to_string(), "b\nc");
        typ(&mut m, &mut ed, ".");
        assert_eq!(ed.current_buffer().to_string(), "c");
    }

    #[test]
    fn r05_yy_empty_line_p() {
        vi_normal!(ed, m, "abc\n\ndef", 4);
        typ(&mut m, &mut ed, "yyp");
        assert_eq!(ed.current_buffer().to_string(), "abc\n\n\ndef");
    }

    #[test]
    fn r06_df_not_found_deletes_nothing() {
        vi_normal!(ed, m, "abc\nx", 0);
        typ(&mut m, &mut ed, "dfx");
        assert_eq!(ed.current_buffer().to_string(), "abc\nx");
    }

    #[test]
    fn r07_dw_last_word_keeps_newline() {
        vi_normal!(ed, m, "ab cd\nef", 3);
        typ(&mut m, &mut ed, "dw");
        assert_eq!(ed.current_buffer().to_string(), "ab \nef");
    }

    #[test]
    fn r08_up_first_line_no_history_keeps_cursor() {
        editor!(ed, NO_HISTORY);
        let mut m = keymap::Emacs::new();
        ed.insert_str_after_cursor("abc\ndef").unwrap();
        ed.move_cursor_to(1).unwrap();
        keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
        assert_eq!(ed.cursor(), 1);
    }

    #[test]
    fn r09_cc_dot() {
        vi_normal!(ed, m, "abc\ndef", 0);
        typ(&mut m, &mut ed, "ccx");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "x\ndef");
        typ(&mut m, &mut ed, "j.");
        assert_eq!(ed.current_buffer().to_string(), "x\nx");
    }

    #[test]
    fn r10_big_c_dot() {
        vi_normal!(ed, m, "abc\ndef", 1);
        typ(&mut m, &mut ed, "Cx");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "ax\ndef");
        typ(&mut m, &mut ed, "j.");
        assert_eq!(ed.current_buffer().to_string(), "ax\ndx");
        typ(&mut m, &mut ed, "0x");
        assert_eq!(ed.current_buffer().to_string(), "ax\nx");
    }

    #[test]
    fn r12_dd_last_line_undo_cursor() {
        vi_normal!(ed, m, "ab\ncd", 3);
        typ(&mut m, &mut ed, "dd");
        assert_eq!(state(&ed), ("ab".into(), 0));
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "ab\ncd");
        assert_eq!(ed.cursor(), 3);
    }
}

mod vi_lines2 {
    use super::*;

    #[test]
    fn s01_x_then_dd_dot() {
        vi_normal!(ed, m, "ab\ncd\nef", 0);
        typ(&mut m, &mut ed, "xjdd");
        assert_eq!(ed.current_buffer().to_string(), "b\nef");
        typ(&mut m, &mut ed, ".");
        assert_eq!(ed.current_buffer().to_string(), "b");
    }

    #[test]
    fn s02_j_dot() {
        vi_normal!(ed, m, "a\nb\nc\nd", 0);
        typ(&mut m, &mut ed, "J.");
        assert_eq!(ed.current_buffer().to_string(), "a b c\nd");
    }

    #[test]
    fn s03_o_undo() {
        vi_normal!(ed, m, "abc", 0);
        typ(&mut m, &mut ed, "oxx");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "abc");
        typ(&mut m, &mut ed, "Oy");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "y\nabc");
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "abc");
    }

    #[test]
    fn s04_insert_left_enter_undo() {
        editor!(ed, NO_HISTORY);
        let mut m = keymap::Vi::new();
        m.init(&mut ed);
        typ(&mut m, &mut ed, "abc \\");
        keys(&mut m, &mut ed, &[key(KeyCode::Left), enter()]);
        typ(&mut m, &mut ed, "x");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "abc \nx\\");
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "abc \\");
    }

    #[test]
    fn s05_insert_left_enter_dot() {
        editor!(ed, NO_HISTORY);
        let mut m = keymap::Vi::new();
        m.init(&mut ed);
        typ(&mut m, &mut ed, "abc \\");
        keys(&mut m, &mut ed, &[key(KeyCode::Left), enter()]);
        typ(&mut m, &mut ed, "x");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "abc \nx\\");
        // cursor on x; . inserts "\nx" before it
        typ(&mut m, &mut ed, ".");
        assert_eq!(ed.current_buffer().to_string(), "abc \n\nxx\\");
    }

    #[test]
    fn s06_r_enter() {
        vi_normal!(ed, m, "ab \\", 0);
        typ(&mut m, &mut ed, "r");
        keys(&mut m, &mut ed, &[enter()]);
        // vim: replaces a with a newline, stays in normal mode
        assert_eq!(ed.current_buffer().to_string(), "\nb \\");
        typ(&mut m, &mut ed, "x");
        assert_eq!(ed.current_buffer().to_string(), "\n \\");
    }

    #[test]
    fn s07_d_enter() {
        vi_normal!(ed, m, "ab \\", 1);
        typ(&mut m, &mut ed, "d");
        keys(&mut m, &mut ed, &[enter()]);
        typ(&mut m, &mut ed, "x");
        let s = ed.current_buffer().to_string();
        assert!(!s.contains("a\n"), "{:?}", s);
    }

    #[test]
    fn s08_ojk() {
        editor!(ed, NO_HISTORY);
        let mut m = keymap::Vi::new();
        m.set_esc_sequence('j', 'k', 100000);
        m.init(&mut ed);
        typ(&mut m, &mut ed, "abc");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "ojk");
        assert_eq!(state(&ed), ("abc\n".into(), 4));
        typ(&mut m, &mut ed, "ix");
        assert_eq!(ed.current_buffer().to_string(), "abc\nx");
    }

    #[test]
    fn s09_enter_jk() {
        editor!(ed, NO_HISTORY);
        let mut m = keymap::Vi::new();
        m.set_esc_sequence('j', 'k', 100000);
        m.init(&mut ed);
        typ(&mut m, &mut ed, "ab \\");
        keys(&mut m, &mut ed, &[enter()]);
        typ(&mut m, &mut ed, "jk");
        assert_eq!(state(&ed), ("ab \\\n".into(), 5));
        typ(&mut m, &mut ed, ".");
        assert_eq!(ed.current_buffer().to_string(), "ab \\\nab \\\n");
    }

    #[test]
    fn s10_put_count_and_undo() {
        vi_normal!(ed, m, "a\nb", 0);
        typ(&mut m, &mut ed, "yy2p");
        assert_eq!(state(&ed), ("a\na\na\nb".into(), 2));
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "a\nb");
    }

    #[test]
    fn s11_dd_only_line_then_p() {
        vi_normal!(ed, m, "abc", 1);
        typ(&mut m, &mut ed, "dd");
        assert_eq!(state(&ed), ("".into(), 0));
        typ(&mut m, &mut ed, "p");
        assert_eq!(ed.current_buffer().to_string(), "\nabc");
    }

    #[test]
    fn s12_dd_first_line_crlf() {
        vi_normal!(ed, m, "ab\r\ncd", 0);
        typ(&mut m, &mut ed, "dd");
        assert_eq!(state(&ed), ("cd".into(), 0));
        typ(&mut m, &mut ed, "p");
        assert_eq!(ed.current_buffer().to_string(), "cd\nab");
    }

    #[test]
    fn s13_dollar_crlf() {
        vi_normal!(ed, m, "ab\r\ncd", 0);
        typ(&mut m, &mut ed, "$");
        assert_eq!(ed.cursor(), 1);
        typ(&mut m, &mut ed, "l");
        assert_eq!(ed.cursor(), 1);
        typ(&mut m, &mut ed, "j");
        assert_eq!(ed.cursor(), 4);
        typ(&mut m, &mut ed, "kA!");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "ab!\r\ncd");
    }

    #[test]
    fn s14_count_h_l_x_on_line() {
        vi_normal!(ed, m, "abc\ndef", 5);
        typ(&mut m, &mut ed, "9h");
        assert_eq!(ed.cursor(), 4);
        typ(&mut m, &mut ed, "9l");
        assert_eq!(ed.cursor(), 6);
        typ(&mut m, &mut ed, "9x");
        assert_eq!(state(&ed), ("abc\nde".into(), 5));
    }

    #[test]
    fn s15_j_on_ws_only_next() {
        vi_normal!(ed, m, "abc\n   \nd", 0);
        typ(&mut m, &mut ed, "J");
        assert_eq!(ed.current_buffer().to_string(), "abc\nd");
    }

    #[test]
    fn s16_big_a_dot_other_line() {
        vi_normal!(ed, m, "ab\ncd", 0);
        typ(&mut m, &mut ed, "A!");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "j.");
        assert_eq!(ed.current_buffer().to_string(), "ab!\ncd!");
        typ(&mut m, &mut ed, "kI-");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "j.");
        assert_eq!(ed.current_buffer().to_string(), "-ab!\n-cd!");
    }

    #[test]
    fn s17_tilde_count_line() {
        vi_normal!(ed, m, "ab\ncd", 0);
        typ(&mut m, &mut ed, "5~");
        assert_eq!(state(&ed), ("AB\ncd".into(), 1));
    }

    #[test]
    fn s18_up_in_history_entry_lines() {
        editor!(ed, ["x1\nx2", "y"]);
        let mut m = keymap::Emacs::new();
        typ(&mut m, &mut ed, "x");
        keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
        assert_eq!(state(&ed), ("x1\nx2".into(), 5));
        keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
        assert_eq!(state(&ed), ("x1\nx2".into(), 2));
        keys(&mut m, &mut ed, &[key(KeyCode::Down)]);
        assert_eq!(state(&ed), ("x1\nx2".into(), 5));
        keys(&mut m, &mut ed, &[key(KeyCode::Down)]);
        assert_eq!(state(&ed), ("x".into(), 1));
    }

    #[test]
    fn s19_tab_column() {
        editor!(ed, NO_HISTORY);
        let mut m = keymap::Emacs::new();
        ed.insert_str_after_cursor("\tx\nabcdefg").unwrap();
        ed.move_cursor_to(8).unwrap(); // after "abcde"
        keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
        assert_eq!(ed.cursor(), 2);
    }

    #[test]
    fn s20_cw_last_word() {
        vi_normal!(ed, m, "ab cd\nef", 3);
        typ(&mut m, &mut ed, "cwX");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "ab X\nef");
    }

    #[test]
    fn s21_x_at_last_char_then_cursor() {
        vi_normal!(ed, m, "ab\ncd", 1);
        typ(&mut m, &mut ed, "x");
        assert_eq!(state(&ed), ("a\ncd".into(), 0));
        typ(&mut m, &mut ed, "x");
        assert_eq!(state(&ed), ("\ncd".into(), 0));
        typ(&mut m, &mut ed, "x");
        assert_eq!(state(&ed), ("\ncd".into(), 0));
    }
}

mod vi_lines3 {
    use super::*;

    #[test]
    fn t01_yy_keeps_cursor() {
        vi_normal!(ed, m, "abc\ndef", 6);
        typ(&mut m, &mut ed, "yy");
        assert_eq!(ed.cursor(), 6);
    }

    #[test]
    fn t02_cc_undo() {
        vi_normal!(ed, m, "abc\ndef\nghi", 5);
        typ(&mut m, &mut ed, "ccxy");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "abc\nxy\nghi");
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "abc\ndef\nghi");
    }

    #[test]
    fn t03_dd_middle_undo_redo() {
        vi_normal!(ed, m, "abc\ndef\nghi", 5);
        typ(&mut m, &mut ed, "dd");
        assert_eq!(state(&ed), ("abc\nghi".into(), 4));
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "abc\ndef\nghi");
        keys(&mut m, &mut ed, &[ctrl('r')]);
        assert_eq!(ed.current_buffer().to_string(), "abc\nghi");
    }

    #[test]
    fn t04_o_dot_count() {
        vi_normal!(ed, m, "abc", 0);
        typ(&mut m, &mut ed, "ox");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "2.");
        assert_eq!(ed.current_buffer().to_string(), "abc\nx\nx\nx");
    }

    #[test]
    fn t05_insert_down_then_type_dot() {
        editor!(ed, NO_HISTORY);
        let mut m = keymap::Vi::new();
        m.init(&mut ed);
        ed.insert_str_after_cursor("ab\ncd").unwrap();
        ed.move_cursor_to(1).unwrap();
        keys(&mut m, &mut ed, &[key(KeyCode::Down)]);
        assert_eq!(ed.cursor(), 4);
        typ(&mut m, &mut ed, "X");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "ab\ncXd");
    }

    #[test]
    fn t06_j_cursor_on_space() {
        vi_normal!(ed, m, "abc\n  def", 1);
        typ(&mut m, &mut ed, "J");
        assert_eq!(state(&ed), ("abc def".into(), 3));
    }

    #[test]
    fn t07_p_empty_buffer_after_dd_redo() {
        vi_normal!(ed, m, "a\nb", 2);
        typ(&mut m, &mut ed, "ddP");
        assert_eq!(state(&ed), ("b\na".into(), 0));
    }

    #[test]
    fn t08_enter_normal_mode_then_undo() {
        vi_normal!(ed, m, "ab \\", 1);
        keys(&mut m, &mut ed, &[enter()]);
        assert_eq!(state(&ed), ("ab \\\n".into(), 5));
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "ab \\");
    }

    #[test]
    fn t09_k_first_line_vi_keeps_cursor() {
        vi_normal!(ed, m, "abc\ndef", 1);
        typ(&mut m, &mut ed, "k");
        assert_eq!(ed.cursor(), 1);
    }

    #[test]
    fn t10_up_oldest_history_first_line() {
        editor!(ed, ["h1\nh2"]);
        let mut m = keymap::Emacs::new();
        keys(&mut m, &mut ed, &[key(KeyCode::Up), key(KeyCode::Up)]);
        assert_eq!(state(&ed), ("h1\nh2".into(), 2));
        ed.insert_str_after_cursor("X").unwrap();
        keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
        // no older entry: should stay (and keep the edit)
        assert_eq!(state(&ed), ("h1X\nh2".into(), 3));
    }
}

struct TwoComp;
impl Completer for TwoComp {
    fn completions(&mut self, _start: &str) -> Vec<Candidate> {
        vec!["foo".into(), "bar".into()]
    }
}

#[test]
fn paste_closes_completion_list() {
    // Tab after a paste completes the pasted word, not the next item of the
    // old list (that would replace the pasted text).
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Emacs::new();
    m.handle_key(Key::new(KeyCode::Char('\t')), &mut ed, &mut TwoComp)
        .unwrap();
    m.handle_paste("xyz", &mut ed, &mut TwoComp).unwrap();
    m.handle_key(Key::new(KeyCode::Char('\t')), &mut ed, &mut NoComp)
        .unwrap();
    assert_eq!(ed.current_buffer().to_string(), "xyz");
}

fn vi_jk() -> keymap::Vi {
    let mut m = keymap::Vi::new();
    m.set_esc_sequence('j', 'k', 1000);
    m
}

#[test]
fn vi_paste_is_not_esc_sequence() {
    editor!(ed, NO_HISTORY);
    let mut m = vi_jk();
    m.init(&mut ed);
    // typed j then pasted k, pasted j then typed k
    typ(&mut m, &mut ed, "aj");
    m.handle_paste("kxj", &mut ed, &mut NoComp).unwrap();
    typ(&mut m, &mut ed, "k");
    assert!(m.is_insert_mode());
    assert_eq!(ed.current_buffer().to_string(), "ajkxjk");
}

#[test]
fn vi_paste_repeats() {
    editor!(ed, NO_HISTORY);
    let mut m = vi_jk();
    m.init(&mut ed);
    m.handle_paste("fo\no", &mut ed, &mut NoComp).unwrap();
    keys(&mut m, &mut ed, &[esc()]);
    typ(&mut m, &mut ed, ".");
    assert_eq!(ed.current_buffer().to_string(), "fo\nfo\noo");
    // with a count
    editor!(ed2, NO_HISTORY);
    let mut m = vi_jk();
    m.init(&mut ed2);
    keys(&mut m, &mut ed2, &[esc()]);
    typ(&mut m, &mut ed2, "3i");
    m.handle_paste("ab", &mut ed2, &mut NoComp).unwrap();
    keys(&mut m, &mut ed2, &[esc()]);
    assert_eq!(ed2.current_buffer().to_string(), "ababab");
}

#[test]
fn vi_paste_aborts_pending_command() {
    vi_normal!(ed, m, "one two", 0);
    typ(&mut m, &mut ed, "d");
    m.handle_paste("X", &mut ed, &mut NoComp).unwrap();
    // w is a motion, not the end of dw
    typ(&mut m, &mut ed, "w");
    assert_eq!(state(&ed), ("Xone two".into(), 5));
    assert!(m.is_normal_mode());
}

#[test]
fn vi_paste_after_movement_new_insert() {
    // A paste after moving the cursor in insert mode is its own undo step.
    editor!(ed, NO_HISTORY);
    let mut m = vi_jk();
    m.init(&mut ed);
    typ(&mut m, &mut ed, "ab");
    keys(&mut m, &mut ed, &[key(KeyCode::Left)]);
    m.handle_paste("X", &mut ed, &mut NoComp).unwrap();
    keys(&mut m, &mut ed, &[esc()]);
    typ(&mut m, &mut ed, "u");
    assert_eq!(ed.current_buffer().to_string(), "ab");
}

// Second review of the multi-line vi fixes.
mod vi_lines4 {
    use super::*;

    #[test]
    fn p01_dw_empty_line_deletes_line() {
        vi_normal!(ed, m, "ab\n\ncd", 3);
        typ(&mut m, &mut ed, "dw");
        assert_eq!(ed.current_buffer().to_string(), "ab\ncd");
    }

    #[test]
    fn p02_dw_trailing_ws() {
        vi_normal!(ed, m, "ab   \ncd", 2);
        typ(&mut m, &mut ed, "dw");
        assert_eq!(ed.current_buffer().to_string(), "ab\ncd");
    }

    #[test]
    fn p03_dw_last_word_trailing_ws() {
        vi_normal!(ed, m, "ab cd  \nef", 3);
        typ(&mut m, &mut ed, "dw");
        assert_eq!(ed.current_buffer().to_string(), "ab \nef");
    }

    #[test]
    fn p04_cf_not_found_undo() {
        vi_normal!(ed, m, "abc def", 0);
        typ(&mut m, &mut ed, "iXYZ");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "XYZabc def");
        typ(&mut m, &mut ed, "cfq");
        assert!(m.is_normal_mode());
        assert_eq!(ed.current_buffer().to_string(), "XYZabc def");
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "abc def");
    }

    #[test]
    fn p05_x_cf_not_found_dot() {
        vi_normal!(ed, m, "abcdef", 0);
        typ(&mut m, &mut ed, "x");
        typ(&mut m, &mut ed, "cfq");
        typ(&mut m, &mut ed, ".");
        assert_eq!(ed.current_buffer().to_string(), "cdef");
    }

    #[test]
    fn p06_d_alt_enter() {
        vi_normal!(ed, m, "abc def", 1);
        typ(&mut m, &mut ed, "d");
        keys(&mut m, &mut ed, &[alt('\n')]);
        // aborts the d (no newline)
        assert_eq!(state(&ed), ("abc def".into(), 1));
        typ(&mut m, &mut ed, "w");
        assert!(m.is_normal_mode());
        assert_eq!(state(&ed), ("abc def".into(), 4));
    }

    #[test]
    fn p07_c_enter_undo() {
        vi_normal!(ed, m, "abc def", 0);
        typ(&mut m, &mut ed, "iXYZ");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "c");
        keys(&mut m, &mut ed, &[enter()]);
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "abc def");
    }

    #[test]
    fn p08_hist_subset() {
        editor!(ed, ["abc1", "xyz", "abc2"]);
        let mut m = keymap::Emacs::new();
        typ(&mut m, &mut ed, "abc");
        keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
        assert_eq!(state(&ed), ("abc2".into(), 4));
        keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
        assert_eq!(state(&ed), ("abc1".into(), 4));
        keys(&mut m, &mut ed, &[ctrl('a')]);
        typ(&mut m, &mut ed, "Q");
        keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
        assert_eq!(state(&ed), ("Qabc1".into(), 1));
        keys(&mut m, &mut ed, &[key(KeyCode::Down)]);
        assert_eq!(state(&ed), ("abc2".into(), 4));
        keys(&mut m, &mut ed, &[key(KeyCode::Down)]);
        assert_eq!(state(&ed), ("abc".into(), 3));
        keys(&mut m, &mut ed, &[key(KeyCode::Down)]);
        assert_eq!(state(&ed), ("abc".into(), 3));
        keys(&mut m, &mut ed, &[key(KeyCode::Up)]);
        assert_eq!(state(&ed), ("abc2".into(), 4));
    }

    #[test]
    fn p09_three_dot_after_dd() {
        vi_normal!(ed, m, "a\nb\nc\nd\ne", 0);
        typ(&mut m, &mut ed, "dd3.");
        let s = ed.current_buffer().to_string();
        assert!(s == "c\nd\ne" || s == "e", "{s:?}");
        typ(&mut m, &mut ed, "x.");
    }

    #[test]
    fn p10_r_enter_dot_count() {
        vi_normal!(ed, m, "abcdef", 0);
        typ(&mut m, &mut ed, "2r");
        keys(&mut m, &mut ed, &[enter()]);
        assert_eq!(state(&ed), ("\ncdef".into(), 1));
        typ(&mut m, &mut ed, ".");
        assert_eq!(state(&ed), ("\n\nef".into(), 2));
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "\ncdef");
    }

    #[test]
    fn p11_yy_dot_repeats_previous() {
        vi_normal!(ed, m, "abcdef\nx", 0);
        typ(&mut m, &mut ed, "xyy.");
        assert_eq!(ed.current_buffer().to_string(), "cdef\nx");
    }

    #[test]
    fn p12_semicolon_after_not_found() {
        vi_normal!(ed, m, "a.b.c\nx.", 0);
        typ(&mut m, &mut ed, "f.;");
        assert_eq!(ed.cursor(), 3);
        typ(&mut m, &mut ed, ";");
        assert_eq!(ed.cursor(), 3);
        assert!(m.is_normal_mode());
        typ(&mut m, &mut ed, "d;");
        assert_eq!(ed.current_buffer().to_string(), "a.b.c\nx.");
        typ(&mut m, &mut ed, ",");
        assert_eq!(ed.cursor(), 1);
    }

    #[test]
    fn p13_yf_return_pos() {
        vi_normal!(ed, m, "abc.def", 1);
        typ(&mut m, &mut ed, "yf.P");
        assert_eq!(ed.current_buffer().to_string(), "abc.bc.def");
    }

    #[test]
    fn p14_big_c_undo() {
        vi_normal!(ed, m, "abc\ndef", 1);
        typ(&mut m, &mut ed, "Cxy");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "abc\ndef");
    }

    #[test]
    fn p15_o_count_dot_twice() {
        vi_normal!(ed, m, "abc", 0);
        typ(&mut m, &mut ed, "2ox");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "abc\nx\nx");
        typ(&mut m, &mut ed, ".");
        assert_eq!(ed.current_buffer().to_string(), "abc\nx\nx\nx\nx");
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "abc\nx\nx");
    }

    #[test]
    fn p16_3o_undo_once() {
        vi_normal!(ed, m, "abc", 0);
        typ(&mut m, &mut ed, "3ox");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "abc");
    }

    #[test]
    fn p18_dd_last_empty_line_undo_redo() {
        vi_normal!(ed, m, "ab\n", 3);
        typ(&mut m, &mut ed, "dd");
        assert_eq!(state(&ed), ("ab".into(), 0));
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "ab\n");
        keys(&mut m, &mut ed, &[ctrl('r')]);
        assert_eq!(ed.current_buffer().to_string(), "ab");
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "ab\n");
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "");
    }

    #[test]
    fn p19_dd_dot_last_line_then_undo_each() {
        vi_normal!(ed, m, "a\nb\nc", 4);
        typ(&mut m, &mut ed, "dd.");
        assert_eq!(state(&ed), ("a".into(), 0));
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "a\nb");
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "a\nb\nc");
    }

    #[test]
    fn p20_cc_dot_then_other() {
        vi_normal!(ed, m, "abc\ndef\nghi", 0);
        typ(&mut m, &mut ed, "ccX");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "j.j.");
        assert_eq!(ed.current_buffer().to_string(), "X\nX\nX");
        assert!(m.is_normal_mode());
        typ(&mut m, &mut ed, "uuu");
        assert_eq!(ed.current_buffer().to_string(), "abc\ndef\nghi");
    }

    #[test]
    fn p21_big_c_dot_count() {
        vi_normal!(ed, m, "abc\ndef", 1);
        typ(&mut m, &mut ed, "Cx");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "j0.");
        assert_eq!(ed.current_buffer().to_string(), "ax\nx");
        assert!(m.is_normal_mode());
        typ(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "ax\ndef");
    }

    #[test]
    fn p22_esc_seq_after_big_c() {
        editor!(ed, NO_HISTORY);
        let mut m = vi_jk();
        m.init(&mut ed);
        typ(&mut m, &mut ed, "abc");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "0lCxyjk");
        assert!(m.is_normal_mode());
        assert_eq!(ed.current_buffer().to_string(), "axy");
        typ(&mut m, &mut ed, "0.");
        assert_eq!(ed.current_buffer().to_string(), "xy");
    }

    #[test]
    fn p23_count_big_o_multiline_text() {
        vi_normal!(ed, m, "abc", 0);
        typ(&mut m, &mut ed, "2Oa");
        keys(&mut m, &mut ed, &[alt('\n')]);
        typ(&mut m, &mut ed, "b");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "a\nb\na\nb\nabc");
    }

    #[test]
    fn p24_count_o_multiline_text() {
        vi_normal!(ed, m, "abc", 0);
        typ(&mut m, &mut ed, "2oa");
        keys(&mut m, &mut ed, &[alt('\n')]);
        typ(&mut m, &mut ed, "b");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "abc\na\nb\na\nb");
    }

    #[test]
    fn p25_c_paste_undo() {
        vi_normal!(ed, m, "abc def", 0);
        typ(&mut m, &mut ed, "iXYZ");
        keys(&mut m, &mut ed, &[esc()]);
        typ(&mut m, &mut ed, "c");
        m.handle_paste("Q", &mut ed, &mut NoComp).unwrap();
        typ(&mut m, &mut ed, "uu");
        assert_eq!(ed.current_buffer().to_string(), "abc def");
    }

    #[test]
    fn p26_dot_cf_not_found_runs_text_as_commands() {
        vi_normal!(ed, m, "ab.cd\nxyz\nkeep", 0);
        typ(&mut m, &mut ed, "cf.dd");
        keys(&mut m, &mut ed, &[esc()]);
        assert_eq!(ed.current_buffer().to_string(), "ddcd\nxyz\nkeep");
        typ(&mut m, &mut ed, "j0.");
        // no . on the line: nothing changes (vim)
        assert_eq!(ed.current_buffer().to_string(), "ddcd\nxyz\nkeep");
        assert!(m.is_normal_mode());
    }

    #[test]
    fn p17_d3w_d2w() {
        vi_normal!(ed, m, "a b\nc d e", 0);
        typ(&mut m, &mut ed, "d3w");
        assert_eq!(ed.current_buffer().to_string(), "d e");
        vi_normal!(ed2, m2, "a b\n  c d", 0);
        typ(&mut m2, &mut ed2, "d2w");
        assert_eq!(ed2.current_buffer().to_string(), "\n  c d");
    }
}

#[test]
fn emacs_paste_ends_last_arg() {
    editor!(ed, ["a b1", "c d2"]);
    let mut m = keymap::Emacs::new();
    keys(&mut m, &mut ed, &[alt('.')]);
    m.handle_paste(" x ", &mut ed, &mut NoComp).unwrap();
    keys(&mut m, &mut ed, &[alt('.')]);
    assert_eq!(ed.current_buffer().to_string(), "d2 x d2");
}

#[test]
fn no_hidden_completion_list() {
    // A 2 row terminal and a clipped line: no room for a completion list, it
    // is not kept (Enter is not used up closing it).
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(Some((5, 2))));
    editor!(ed, NO_HISTORY);
    let mut m = keymap::Emacs::new();
    ed.insert_pasted("ab\nc\nd").unwrap();
    let mut c = BasicCompleter::new(vec!["dx", "dy"]);
    m.handle_key(Key::new(KeyCode::Char('\t')), &mut ed, &mut c)
        .unwrap();
    let done = m.handle_key(enter(), &mut ed, &mut NoComp).unwrap();
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(None));
    assert!(done);
}

/// Bugs found by the differential test against Neovim (test_vim.rs).
mod vim_diff {
    use super::*;

    /// Type keys, ESC is Esc.
    fn vt(m: &mut keymap::Vi, ed: &mut Editor, s: &str) {
        let ks: Vec<Key> = s
            .chars()
            .map(|c| if c == '\x1B' { esc() } else { k(c) })
            .collect();
        keys(m, ed, &ks);
    }

    #[test]
    fn r_and_tilde_keep_register() {
        vi_normal!(ed, m, "abc", 0);
        vt(&mut m, &mut ed, "xrzp");
        assert_eq!(state(&ed), ("zac".into(), 1));
        vi_normal!(ed, m, "ab", 0);
        vt(&mut m, &mut ed, "x~p");
        assert_eq!(ed.current_buffer().to_string(), "Ba");
    }

    #[test]
    fn count_does_not_leak() {
        // the count of 2. was used by the s after it
        vi_normal!(ed, m, "abc abc\n b. cd \nab ee", 10);
        vt(&mut m, &mut ed, "~2.syyy\x1B");
        assert_eq!(ed.current_buffer().to_string(), "abc abc\n b. Cyyy \nab ee");
    }

    #[test]
    fn d0_repeat_and_count() {
        // the 0 after a count (. or 2d0) was a digit, d stayed pending
        vi_normal!(ed, m, " ee abc cd", 3);
        vt(&mut m, &mut ed, "d0.");
        assert_eq!(state(&ed), (" abc cd".into(), 0));
        assert!(m.is_normal_mode());
        vi_normal!(ed, m, "abcdef", 4);
        vt(&mut m, &mut ed, "2d0");
        assert_eq!(state(&ed), ("ef".into(), 0));
    }

    #[test]
    fn repeat_text_objects() {
        vi_normal!(ed, m, "ab cd ef gh", 0);
        vt(&mut m, &mut ed, "ciwxy\x1Bw.w.");
        assert_eq!(ed.current_buffer().to_string(), "xy xy xy gh");
        vi_normal!(ed, m, "ab (cd) (ef)", 4);
        vt(&mut m, &mut ed, "ca(x\x1Bf(.");
        assert_eq!(ed.current_buffer().to_string(), "ab x x");
        vi_normal!(ed, m, "ab cd ef", 0);
        vt(&mut m, &mut ed, "daw.");
        assert_eq!(ed.current_buffer().to_string(), "ef");
    }

    #[test]
    fn word_objects() {
        // iw on whitespace is the whitespace
        vi_normal!(ed, m, "b.  abc x.y", 2);
        vt(&mut m, &mut ed, "diw");
        assert_eq!(state(&ed), ("b.abc x.y".into(), 2));
        // aw with no whitespace after it takes the whitespace before it
        vi_normal!(ed, m, "ee (ab) cd", 3);
        vt(&mut m, &mut ed, "daw");
        assert_eq!(state(&ed), ("eeab) cd".into(), 2));
        // but not the indent
        vi_normal!(ed, m, "  abc", 3);
        vt(&mut m, &mut ed, "daw");
        assert_eq!(ed.current_buffer().to_string(), "  ");
        // not the newline after it
        vi_normal!(ed, m, "a ye\nab", 2);
        vt(&mut m, &mut ed, "cawzy\x1B");
        assert_eq!(ed.current_buffer().to_string(), "azy\nab");
        // yaw: the cursor at its start
        vi_normal!(ed, m, "a y\nb", 2);
        vt(&mut m, &mut ed, "yaw");
        assert_eq!(ed.cursor(), 1);
        // a count past the end of the line is aborted
        vi_normal!(ed, m, "ab cd", 3);
        vt(&mut m, &mut ed, "d3aw");
        assert_eq!(ed.current_buffer().to_string(), "ab cd");
    }

    #[test]
    fn block_after_cursor() {
        // not in a block: the next one (vim 9.1)
        vi_normal!(ed, m, "ab (cd) ef", 0);
        vt(&mut m, &mut ed, "di(");
        assert_eq!(state(&ed), ("ab () ef".into(), 4));
        vi_normal!(ed, m, "a\n(bc)", 0);
        vt(&mut m, &mut ed, "ya(");
        assert_eq!(ed.cursor(), 2);
        // an unmatched close after the cursor: no
        vi_normal!(ed, m, "a) (b)", 0);
        vt(&mut m, &mut ed, "di(");
        assert_eq!(ed.current_buffer().to_string(), "a) (b)");
        // an unmatched open before it: no
        vi_normal!(ed, m, "(a b (c)", 3);
        vt(&mut m, &mut ed, "di(");
        assert_eq!(ed.current_buffer().to_string(), "(a b (c)");
    }

    #[test]
    fn exclusive_motion_over_lines() {
        // b to the line above does not delete its newline
        vi_normal!(ed, m, "a abc\ncd ab \n ", 6);
        vt(&mut m, &mut ed, "db");
        assert_eq!(ed.current_buffer().to_string(), "a \ncd ab \n ");
        // ... and from the indent it is the lines
        vi_normal!(ed, m, "cd\n ab", 3);
        vt(&mut m, &mut ed, "cBx\x1B");
        assert_eq!(ed.current_buffer().to_string(), "x\n ab");
        // a delete over lines from the indent to the end of a line
        vi_normal!(ed, m, "z\na \n\ncd", 0);
        vt(&mut m, &mut ed, "dE");
        assert_eq!(ed.current_buffer().to_string(), "\ncd");
        // dE to the empty last line
        vi_normal!(ed, m, "ee\nabc\na\n", 7);
        vt(&mut m, &mut ed, "dE");
        assert_eq!(ed.current_buffer().to_string(), "ee\nabc");
    }

    #[test]
    fn w_for_operator() {
        // dw on an empty line deletes the line
        vi_normal!(ed, m, "\n  ee abc", 0);
        vt(&mut m, &mut ed, "dw");
        assert_eq!(ed.current_buffer().to_string(), "  ee abc");
        // the last word of a line
        vi_normal!(ed, m, "  abc\nxyz", 2);
        vt(&mut m, &mut ed, "dw");
        assert_eq!(ed.current_buffer().to_string(), "  \nxyz");
    }

    #[test]
    fn b_at_start_aborts() {
        vi_normal!(ed, m, " \ncd", 0);
        vt(&mut m, &mut ed, "cb");
        assert!(m.is_normal_mode());
        // a count that gets to the start of the buffer at an empty line
        vi_normal!(ed, m, "\ncd ", 1);
        vt(&mut m, &mut ed, "c2b");
        assert!(m.is_normal_mode());
        assert_eq!(ed.current_buffer().to_string(), "\ncd ");
        // getting to the start ends it
        vi_normal!(ed, m, "  b. cd", 2);
        vt(&mut m, &mut ed, "c3by\x1B");
        assert_eq!(ed.current_buffer().to_string(), "yb. cd");
    }

    #[test]
    fn caret_on_blank_line() {
        vi_normal!(ed, m, "b\n   \nq", 4);
        vt(&mut m, &mut ed, "d^");
        assert_eq!(ed.current_buffer().to_string(), "b\n   \nq");
    }

    #[test]
    fn dot_repeats_changes_only() {
        // a yank is not what . repeats
        vi_normal!(ed, m, "ab", 0);
        vt(&mut m, &mut ed, "Az\x1Byw.");
        assert_eq!(ed.current_buffer().to_string(), "abzz");
        // p is
        vi_normal!(ed, m, "ab", 0);
        vt(&mut m, &mut ed, "xp.");
        assert_eq!(ed.current_buffer().to_string(), "baa");
        // J and ~ that did nothing are not
        vi_normal!(ed, m, "ab\ncd", 3);
        vt(&mut m, &mut ed, "xJ.");
        assert_eq!(ed.current_buffer().to_string(), "ab\n");
        vi_normal!(ed, m, "ab\n", 0);
        vt(&mut m, &mut ed, "xj~k.");
        assert_eq!(ed.current_buffer().to_string(), "\n");
    }

    #[test]
    fn put() {
        // text of lines: the cursor at its start
        vi_normal!(ed, m, "a\nb c", 0);
        vt(&mut m, &mut ed, "dEp");
        assert_eq!(state(&ed), (" a\nbc".into(), 1));
        // on an empty line at the cursor
        vi_normal!(ed, m, "ab\n\ncd", 0);
        vt(&mut m, &mut ed, "xjp");
        assert_eq!(ed.current_buffer().to_string(), "b\na\ncd");
        // the line of dd is kept after an operator that failed
        vi_normal!(ed, m, "ab\ncd", 0);
        vt(&mut m, &mut ed, "dddfzP");
        assert_eq!(ed.current_buffer().to_string(), "ab\ncd");
    }

    #[test]
    fn undo_after_nothing() {
        // x on an empty buffer is not a change for undo
        vi_normal!(ed, m, "abc", 1);
        vt(&mut m, &mut ed, "ddxu");
        assert_eq!(ed.current_buffer().to_string(), "abc");
    }

    #[test]
    fn up_down_column() {
        // $ keeps the end of the line
        vi_normal!(ed, m, "(ab)\n\nabcdef", 0);
        vt(&mut m, &mut ed, "$jj");
        assert_eq!(ed.cursor(), 11);
        vt(&mut m, &mut ed, "kk");
        assert_eq!(ed.cursor(), 3);
        // the column across a shorter line, not after a change
        vi_normal!(ed, m, "abcd\n\nabcd", 3);
        vt(&mut m, &mut ed, "jj");
        assert_eq!(ed.cursor(), 9);
        vi_normal!(ed, m, "abcd\nab", 3);
        vt(&mut m, &mut ed, "jrzk");
        assert_eq!(ed.cursor(), 1);
    }

    #[test]
    fn empty_line_is_a_word() {
        vi_normal!(ed, m, "ab\n\ncd", 0);
        vt(&mut m, &mut ed, "w");
        assert_eq!(ed.cursor(), 3);
        vt(&mut m, &mut ed, "wb");
        assert_eq!(ed.cursor(), 3);
    }

    #[test]
    fn failed_count_keeps_count() {
        // 3. did nothing (not 3 chars), . after it is rx again
        vi_normal!(ed, m, "abcd", 3);
        vt(&mut m, &mut ed, "rx3.");
        assert_eq!(ed.current_buffer().to_string(), "abcx");
        vt(&mut m, &mut ed, "h.");
        assert_eq!(ed.current_buffer().to_string(), "abxx");
    }

    #[test]
    fn nothing_deleted() {
        // keeps the line of yy
        vi_normal!(ed, m, "ab\ncd", 0);
        vt(&mut m, &mut ed, "yyj0c0z\x1BP");
        assert_eq!(ed.current_buffer().to_string(), "ab\nab\nzcd");
        // D at the end of a line and dd on an empty buffer are not changes
        // for undo
        vi_normal!(ed, m, "ab\n\n", 0);
        vt(&mut m, &mut ed, "xjDu");
        assert_eq!(ed.current_buffer().to_string(), "ab\n\n");
        vi_normal!(ed, m, "a", 0);
        vt(&mut m, &mut ed, "dddd.u");
        assert_eq!(ed.current_buffer().to_string(), "a");
    }

    #[test]
    fn more_puts_and_blocks() {
        // the text of lines put at the end of a line: the cursor at its start
        vi_normal!(ed, m, "  x.x\n abc\n", 9);
        vt(&mut m, &mut ed, "yEp");
        assert_eq!(state(&ed), ("  x.x\n abcc\n\n".into(), 10));
        // a( over lines from the indent deletes the lines
        vi_normal!(ed, m, " (a\nb)\ncd", 2);
        vt(&mut m, &mut ed, "da(");
        assert_eq!(ed.current_buffer().to_string(), "cd");
        // with a count, not the next one
        vi_normal!(ed, m, "(ab) (cd)", 4);
        vt(&mut m, &mut ed, "d2a(");
        assert_eq!(ed.current_buffer().to_string(), "(ab) (cd)");
    }

    #[test]
    fn column_reset_by_other_commands() {
        // a yank or an operator that failed start j/k from the cursor's
        // column (an l that did not move does not)
        vi_normal!(ed, m, "ab\nabc d\nabcdefgh", 0);
        vt(&mut m, &mut ed, "$yyj");
        assert_eq!(ed.cursor(), 4);
        vi_normal!(ed, m, "abcdef\nab\nabcdef", 4);
        vt(&mut m, &mut ed, "jlj");
        assert_eq!(ed.cursor(), 14);
        vi_normal!(ed, m, "a\nabcd", 5);
        vt(&mut m, &mut ed, "kdhj");
        assert_eq!(ed.cursor(), 2);
        // a count keeps it
        vi_normal!(ed, m, "abcd\n\n\nabcd", 3);
        vt(&mut m, &mut ed, "j2j");
        assert_eq!(ed.cursor(), 10);
        // as many lines as there are
        vt(&mut m, &mut ed, "9k");
        assert_eq!(ed.cursor(), 3);
    }

    #[test]
    fn semicolon_after_t() {
        // ; after t does not stay before the same char
        vi_normal!(ed, m, "a,b,c,d", 0);
        vt(&mut m, &mut ed, "t,");
        assert_eq!(ed.cursor(), 0);
        vt(&mut m, &mut ed, ";");
        assert_eq!(ed.cursor(), 2);
        vt(&mut m, &mut ed, ",");
        assert_eq!(ed.cursor(), 2);
        vt(&mut m, &mut ed, "$T,;");
        assert_eq!(ed.cursor(), 4);
    }

    #[test]
    fn failed_count_of_change() {
        // c3f  did nothing (an aborted c), . after it is cf  again
        vi_normal!(ed, m, "a b c", 0);
        vt(&mut m, &mut ed, "cf x\x1B3.");
        assert_eq!(ed.current_buffer().to_string(), "xb c");
        vt(&mut m, &mut ed, ".");
        assert_eq!(ed.current_buffer().to_string(), "xc");
    }

    #[test]
    fn register_of_lines_replaced() {
        // x after yy of the same text puts chars, not a line
        vi_normal!(ed, m, "y\nab", 0);
        vt(&mut m, &mut ed, "yyxjP");
        assert_eq!(ed.current_buffer().to_string(), "\nyab");
        // dd on an empty buffer keeps the lines
        vi_normal!(ed, m, "ab", 0);
        vt(&mut m, &mut ed, "dddd");
        vt(&mut m, &mut ed, "P");
        assert_eq!(ed.current_buffer().to_string(), "ab\n");
        // but one empty line is a line (yanked)
        vi_normal!(ed, m, "", 0);
        vt(&mut m, &mut ed, "ddP");
        assert_eq!(ed.current_buffer().to_string(), "\n");
        vi_normal!(ed, m, "ab\n", 0);
        vt(&mut m, &mut ed, "dd.p");
        assert_eq!(ed.current_buffer().to_string(), "\n");
        // a c or r that failed keeps the column of $
        vi_normal!(ed, m, "\nabcd", 0);
        vt(&mut m, &mut ed, "$ct.j");
        assert_eq!(ed.cursor(), 4);
        vi_normal!(ed, m, "\nabcd", 0);
        vt(&mut m, &mut ed, "$ryj");
        assert_eq!(ed.cursor(), 4);
    }

    #[test]
    fn unicode_words() {
        // a combining mark is part of its char's word
        vi_normal!(ed, m, "e\u{301}a b", 1);
        vt(&mut m, &mut ed, "ciwx\x1B");
        assert_eq!(ed.current_buffer().to_string(), "x b");
        // CJK ideographs, kana and emoji are words of their own (vim)
        vi_normal!(ed, m, "z日本ü か😀😀.", 0);
        vt(&mut m, &mut ed, "w");
        assert_eq!(ed.cursor(), 1);
        vt(&mut m, &mut ed, "w");
        assert_eq!(ed.cursor(), 3);
        vt(&mut m, &mut ed, "e");
        assert_eq!(ed.cursor(), 5);
        vt(&mut m, &mut ed, "w");
        assert_eq!(ed.cursor(), 6);
        vt(&mut m, &mut ed, "w");
        assert_eq!(ed.cursor(), 8);
        vt(&mut m, &mut ed, "b");
        assert_eq!(ed.cursor(), 6);
        vt(&mut m, &mut ed, "b");
        assert_eq!(ed.cursor(), 5);
        // a WORD is all of it
        vt(&mut m, &mut ed, "0W");
        assert_eq!(ed.cursor(), 5);
    }

    #[test]
    fn tab_in_pending_command() {
        // Tab after f, t or r is the char (not completion)
        vi_normal!(ed, m, "a\tb\tc", 0);
        vt(&mut m, &mut ed, "2f\t");
        assert_eq!(ed.cursor(), 3);
        vt(&mut m, &mut ed, "0dt\t");
        assert_eq!(ed.current_buffer().to_string(), "\tb\tc");
        vt(&mut m, &mut ed, "lr\t");
        assert_eq!(ed.current_buffer().to_string(), "\t\t\tc");
    }

    #[test]
    fn column_review() {
        // Up and Down in insert mode keep the column
        vi_normal!(ed, m, "abcdefghij\nab\nabcdefghij", 0);
        vt(&mut m, &mut ed, "GA");
        keys(&mut m, &mut ed, &[key(KeyCode::Up), key(KeyCode::Up)]);
        assert_eq!(ed.cursor(), 10);
        // a count with 0
        vi_normal!(ed, m, "abcdefghij\nab\nabcdefghij\nab\nabcdefghij", 9);
        vt(&mut m, &mut ed, "j10j");
        assert_eq!(ed.cursor(), 37);
        // h and l that moved (and back) start from the cursor's column
        vi_normal!(ed, m, "abcdefghij\nab\nabcdefghij", 22);
        vt(&mut m, &mut ed, "khlk");
        assert_eq!(ed.cursor(), 1);
        // a text object that failed too (not a motion that failed)
        vi_normal!(ed, m, "a \u{e9}\n ", 2);
        vt(&mut m, &mut ed, "jda(k");
        assert_eq!(ed.cursor(), 0);
    }

    #[test]
    fn column_not_from_another_entry() {
        // the column of the other history entry is not used
        editor!(ed, ["abcd\ne", "abcdefgh\nxyzuvw"]);
        let mut m = keymap::Vi::new();
        m.init(&mut ed);
        keys(&mut m, &mut ed, &[esc()]);
        vt(&mut m, &mut ed, "kkkk");
        assert_eq!(state(&ed), ("abcd\ne".into(), 0));
        editor!(ed2, ["abc\nde", "abcdefgh\nxyzuvw"]);
        let mut e = keymap::Emacs::new();
        keys(&mut e, &mut ed2, &[key(KeyCode::Up); 4]);
        assert_eq!(state(&ed2), ("abc\nde".into(), 2));
        // emacs: Left and Right start from the cursor's column
        editor!(ed3, NO_HISTORY);
        ed3.insert_str_after_cursor("abcdefghij\nab\nabcdefghij")
            .unwrap();
        let ks = [KeyCode::Up, KeyCode::Left, KeyCode::Right, KeyCode::Up];
        keys(&mut e, &mut ed3, &ks.map(key));
        assert_eq!(ed3.cursor(), 2);
    }

    #[test]
    fn state_of_the_line_before() {
        // all the lines deleted in one line, the next starts with one empty
        // line (dd yanks it)
        let mut m = keymap::Vi::new();
        {
            editor!(ed, NO_HISTORY);
            m.init(&mut ed);
            vt(&mut m, &mut ed, "abc\x1Bdd");
            assert_eq!(ed.current_buffer().to_string(), "");
        }
        editor!(ed, NO_HISTORY);
        m.init(&mut ed);
        vt(&mut m, &mut ed, "\x1Bddp");
        assert_eq!(ed.current_buffer().to_string(), "\n");
    }

    #[test]
    fn count_of_change_to_the_same_text() {
        // 5. did change (to the same text), . is 5rb
        vi_normal!(ed, m, "bbbbbbbbaaaaaa", 0);
        vt(&mut m, &mut ed, "2rb5.3l.");
        assert_eq!(ed.current_buffer().to_string(), "bbbbbbbbbbbbba");
    }

    #[test]
    fn capital_s_is_cc() {
        vi_normal!(ed, m, "ab\n  cd ef\ngh", 5);
        vt(&mut m, &mut ed, "Sx\x1B");
        assert_eq!(ed.current_buffer().to_string(), "ab\nx\ngh");
        vt(&mut m, &mut ed, "j.");
        assert_eq!(ed.current_buffer().to_string(), "ab\nx\nx");
        vt(&mut m, &mut ed, "u");
        assert_eq!(ed.current_buffer().to_string(), "ab\nx\ngh");
    }
}
