//! Multi-line editing tests (buffers with newlines).
use crate::{
    BasicCompleter, Completer, DefaultEditorRules, Editor, History, KeyMap, Prompt, keymap,
};
use sl_console::event::{Key, KeyCode, KeyMod};

struct NoComp;
impl Completer for NoComp {
    fn completions(&mut self, _start: &str) -> Vec<String> {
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
        fn completions(&mut self, start: &str) -> Vec<String> {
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
    let words = |s| crate::divide_words_by_space(&crate::Buffer::from(s));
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
