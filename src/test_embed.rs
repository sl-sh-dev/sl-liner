//! Tests for programs that draw around the editor: a status line below it and
//! output above it (set_reserved_rows, screen_layout and erase_display).
use crate::test_display::{BACK, Scr, Shared, oracle};
use crate::{
    BasicCompleter, Buffer, DefaultEditorRules, Editor, Emacs, EmptyCompleter, History, KeyMap,
    Prompt, ScreenLayout,
};
use sl_console::event::{Key, KeyCode};
use std::cell::RefCell;
use std::rc::Rc;

type Out = Rc<RefCell<Vec<u8>>>;

fn take(out: &Out) -> String {
    String::from_utf8(std::mem::take(&mut *out.borrow_mut())).unwrap()
}

/// Run test with an editor on a w x h terminal, nothing it wrote is taken yet.
fn with_editor(
    (w, h): (usize, usize),
    prompt: &str,
    init: &str,
    test: impl FnOnce(&mut Editor<'_>, &Out),
) {
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(Some((w, h))));
    BACK.with(|b| b.borrow_mut().clear());
    let out = Out::default();
    let mut shared = Shared(out.clone());
    let mut history = History::new();
    let mut buf = String::new();
    let rules = DefaultEditorRules::default();
    let mut ed = Editor::new_with_init_buffer(
        &mut shared,
        Prompt::from(prompt),
        None,
        &mut history,
        &mut buf,
        Buffer::from(init),
        &rules,
    )
    .unwrap();
    test(&mut ed, &out);
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(None));
}

/// The screen with what the editor wrote when it was created, without the ⏎
/// line (its width depends on the terminal).
fn start(w: usize, h: usize, deferred: bool, out: &Out) -> Scr {
    let mut scr = Scr::new(w, h, deferred);
    let init = take(out);
    let k = init.find("\r \r").unwrap() + 3;
    scr.feed(&init[k..]);
    scr
}

/// Write a status line below the editor and put the cursor back.
fn status(layout: ScreenLayout) -> String {
    let down = layout.rows - layout.cursor_row;
    let mut s = format!("{}=\x1b[{down}A\r", "\r\n".repeat(down));
    if layout.cursor_col > 0 {
        s.push_str(&format!("\x1b[{}C", layout.cursor_col));
    }
    s
}

fn layout(cursor_row: usize, cursor_col: usize, rows: usize) -> ScreenLayout {
    ScreenLayout {
        cursor_row,
        cursor_col,
        rows,
    }
}

#[test]
fn random_status_and_output() {
    // Random edits with a status line below and output written above: the
    // editor, the status line and the cursor are where screen_layout says and
    // only output (all of it, in order) goes to the scrollback.
    let prompts = ["$ ", "\x1b[31m>\x1b[0m ", "\u{4e2d}> ", ""];
    let alpha = [
        "a",
        "b",
        "\u{4e2d}",
        "\n",
        "\t",
        "e\u{301}",
        "\n",
        "\u{1f980}",
    ];
    let mut seed = 11_u64;
    let mut rand = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n.max(1)
    };
    let mut clipped = 0;
    for trial in 0..200 {
        let (w, h) = (5 + rand(12), 3 + rand(8));
        let reserved = 1 + rand(h - 2);
        let deferred = rand(2) == 0;
        let prompt = prompts[rand(prompts.len())];
        with_editor((w, h), prompt, "", |ed, out| {
            ed.set_reserved_rows(reserved);
            let mut scr = start(w, h, deferred, out);
            scr.feed(&status(ed.screen_layout()));
            let mut lines = 0;
            for step in 0..60 {
                let len = ed.current_buffer().num_graphemes();
                match rand(6) {
                    0 | 1 => {
                        let s: String = (0..rand(8)).map(|_| alpha[rand(alpha.len())]).collect();
                        ed.insert_str_after_cursor(&s).unwrap();
                    }
                    2 => ed.delete_before_cursor().unwrap(),
                    3 => ed.move_cursor_to(rand(len + 1)).unwrap(),
                    _ => {
                        ed.erase_display().unwrap();
                        assert_eq!(ed.screen_layout(), ScreenLayout::default());
                        scr.feed(&take(out));
                        assert_eq!(scr.c, 0);
                        assert!((scr.r..h).all(|r| scr.row(r).is_empty()));
                        for _ in 0..1 + rand(3) {
                            scr.feed(&format!("o{lines}\r\n"));
                            lines += 1;
                        }
                        ed.display_term().unwrap();
                    }
                }
                scr.feed(&take(out));
                let l = ed.screen_layout();
                let text = ed.current_buffer().to_string();
                let ctx = format!(
                    "trial {trial} step {step} {w}x{h} reserved {reserved} deferred {deferred} \
                     prompt {prompt:?} text {text:?} cursor {} {l:?}",
                    ed.cursor()
                );
                assert!(l.rows <= (h - reserved).max(1), "{ctx}");
                assert!(l.cursor_row < l.rows, "{ctx}");
                scr.feed(&status(l));
                assert_eq!(scr.c, l.cursor_col, "{ctx}");

                let first = scr.r - l.cursor_row;
                let rows = oracle(prompt, &text, w);
                let shown: Vec<_> = (first..first + l.rows).map(|r| scr.row(r)).collect();
                // The end of the text at the margin puts the cursor on a row
                // the oracle does not have.
                let mut all = rows.clone();
                all.push(String::new());
                assert!(all.windows(l.rows).any(|w| w == shown), "{ctx}: {shown:?}");
                clipped += usize::from(l.rows < rows.len());
                assert_eq!(scr.row(first + l.rows), "=", "{ctx}");
                assert!(
                    (first + l.rows + 1..h).all(|r| scr.row(r).is_empty()),
                    "{ctx}"
                );
                let mut above = BACK.with(|b| b.borrow().clone());
                above.extend((0..first).map(|r| scr.row(r)));
                let expected: Vec<_> = (0..lines).map(|i| format!("o{i}")).collect();
                assert_eq!(above, expected, "{ctx}");
            }
        });
    }
    assert!(clipped > 500, "tall buffers were tested ({clipped})");
}

#[test]
fn no_reserved_rows_uses_the_screen() {
    // The default: a tall buffer uses all of the screen (one spare row).
    with_editor((20, 6), "$ ", "", |ed, out| {
        ed.insert_pasted("1\n2\n3\n4\n5\n6\n7\n8").unwrap();
        assert_eq!(ed.screen_layout(), layout(4, 3, 5));
        take(out);
        // Setting 0 writes the same bytes.
        ed.display_term().unwrap();
        let default = take(out);
        ed.set_reserved_rows(0);
        assert_eq!(take(out), "");
        ed.display_term().unwrap();
        assert_eq!(take(out), default);
        ed.set_reserved_rows(2);
        ed.display_term().unwrap();
        assert_eq!(ed.screen_layout(), layout(2, 3, 3));
    });
}

#[test]
fn reserve_more_than_the_screen() {
    // At least one row, the one with the cursor.
    for reserved in [5, 6, 7, usize::MAX] {
        with_editor((20, 6), "$ ", "", |ed, out| {
            ed.set_reserved_rows(reserved);
            let mut scr = start(20, 6, true, out);
            ed.insert_pasted("one\ntwo\nthree").unwrap();
            scr.feed(&take(out));
            assert_eq!(ed.screen_layout(), layout(0, 7, 1));
            assert_eq!(scr.row(0), "  three");
            assert_eq!(scr.scrolls, 0);
        });
    }
}

#[test]
fn completions_leave_reserved_rows() {
    let words: Vec<String> = (0..40).map(|i| format!("word{i:02}")).collect();
    with_editor((20, 8), "$ ", "", |ed, out| {
        ed.set_reserved_rows(3);
        let mut scr = start(20, 8, true, out);
        ed.insert_str_after_cursor("wo").unwrap();
        let mut completer = BasicCompleter::new(words);
        // Completes to the common prefix, then shows the list and goes through
        // it.
        ed.complete(&mut completer).unwrap();
        assert_eq!(ed.screen_layout(), layout(0, 6, 1));
        for _ in 0..30 {
            ed.complete(&mut completer).unwrap();
            scr.feed(&take(out));
            let l = ed.screen_layout();
            assert!(l.rows > 1 && l.rows <= 5, "{l:?}");
            scr.feed(&status(l));
            assert_eq!((scr.r, scr.c), (l.cursor_row, l.cursor_col));
            assert!(scr.row(l.cursor_row).starts_with("$ wo"));
            assert_eq!(scr.row(l.rows), "=");
            assert_eq!(scr.scrolls, 0);
        }
        // The list is erased as well, and shown again.
        let before = ed.screen_layout();
        ed.erase_display().unwrap();
        scr.feed(&take(out));
        assert!((0..8).all(|r| scr.row(r).is_empty()));
        ed.display_term().unwrap();
        assert_eq!(ed.screen_layout(), before);
    });
}

#[test]
fn erase_keeps_the_line() {
    with_editor((20, 6), "$ ", "", |ed, out| {
        let mut scr = start(20, 6, true, out);
        ed.insert_pasted("ab\ncd").unwrap();
        ed.move_cursor_to(1).unwrap();
        let before = ed.screen_layout();
        assert_eq!(before, layout(0, 3, 2));
        ed.erase_display().unwrap();
        scr.feed(&take(out));
        // Again does nothing.
        ed.erase_display().unwrap();
        assert_eq!(take(out), "");
        assert_eq!(ed.current_buffer().to_string(), "ab\ncd");
        assert_eq!(ed.cursor(), 1);
        // Drawn when released, not while held.
        ed.hold_display(true).unwrap();
        ed.display_term().unwrap();
        assert_eq!(take(out), "");
        ed.hold_display(false).unwrap();
        scr.feed(&take(out));
        assert_eq!(ed.screen_layout(), before);
        assert_eq!([scr.row(0), scr.row(1)], ["$ ab", "  cd"]);
        // An edit shows an erased editor.
        ed.erase_display().unwrap();
        ed.undo();
        ed.insert_after_cursor('x').unwrap();
        assert!(ed.screen_layout().rows > 0);
    });
}

#[test]
fn erase_keeps_first_prompt_lines() {
    with_editor((20, 6), "[dir]\n$ ", "", |ed, out| {
        let mut scr = start(20, 6, true, out);
        ed.insert_str_after_cursor("ab").unwrap();
        assert_eq!(ed.screen_layout(), layout(0, 4, 1));
        ed.erase_display().unwrap();
        scr.feed(&take(out));
        assert_eq!((scr.r, scr.c), (1, 0));
        scr.feed("output\r\n");
        ed.display_term().unwrap();
        scr.feed(&take(out));
        assert_eq!(
            [scr.row(0), scr.row(1), scr.row(2)],
            ["[dir]", "output", "$ ab"]
        );
    });
}

#[test]
fn first_display_can_be_dropped() {
    // The editor draws itself when created, before rows can be reserved.  A
    // program with its own output buffer can erase and drop that.
    with_editor((20, 6), "$ ", "1\n2\n3\n4\n5\n6\n7\n8", |ed, out| {
        ed.set_reserved_rows(3);
        ed.erase_display().unwrap();
        take(out);
        let mut scr = Scr::new(20, 6, true);
        ed.display_term().unwrap();
        scr.feed(&take(out));
        assert_eq!(ed.screen_layout(), layout(1, 3, 2));
        assert_eq!([scr.row(0), scr.row(1)], ["  7", "  8"]);
        assert_eq!(scr.scrolls, 0);
    });
}

#[test]
fn done_line_is_complete_and_not_erased() {
    // Enter writes all of the line, reserved rows or not, and it stays.
    let done = |reserved| {
        let mut all = vec![];
        with_editor((20, 6), "$ ", "", |ed, out| {
            ed.set_reserved_rows(reserved);
            let mut scr = start(20, 6, true, out);
            ed.insert_pasted("1\n2\n3\n4\n5\n6\n7\n8").unwrap();
            let enter = Key::new(KeyCode::Char('\n'));
            let mut keymap = Emacs::new();
            assert!(
                keymap
                    .handle_key(enter, ed, &mut EmptyCompleter::new())
                    .unwrap()
            );
            scr.feed(&take(out));
            assert_eq!(ed.screen_layout(), ScreenLayout::default());
            ed.erase_display().unwrap();
            assert_eq!(take(out), "");
            all = BACK.with(|b| b.borrow().clone());
            all.extend((0..6).map(|r| scr.row(r)));
        });
        all
    };
    let expected = ["$ 1", "  2", "  3", "  4", "  5", "  6", "  7", "  8", ""];
    assert_eq!(done(0), expected);
    assert_eq!(done(3), expected);
}
