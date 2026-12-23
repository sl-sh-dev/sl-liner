//! Terminal drawing tests: an emulator (deferred and immediate wrap) checks
//! the display against an independent layout model, with clipping (a buffer
//! taller than the screen), colors and autosuggestions.
use crate::terminal::{Metrics, Terminal};
use crate::{Buffer, ColorClosure};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

thread_local! {
    pub static BACK: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) struct Scr {
    pub w: usize,
    pub h: usize,
    pub grid: Vec<Vec<String>>,
    pub r: usize,
    pub c: usize,
    pub pending: bool,
    pub deferred: bool,
    pub scrolls: usize,
}

impl Scr {
    pub fn new(w: usize, h: usize, deferred: bool) -> Self {
        Scr {
            w,
            h,
            grid: vec![vec![String::new(); w]; h],
            r: 0,
            c: 0,
            pending: false,
            deferred,
            scrolls: 0,
        }
    }
    fn lf(&mut self) {
        if self.r + 1 == self.h {
            let gone = self.grid.remove(0);
            BACK.with(|b| {
                b.borrow_mut().push(
                    gone.iter()
                        .map(|c| {
                            if c.is_empty() {
                                " "
                            } else if c == "\0" {
                                ""
                            } else {
                                c.as_str()
                            }
                        })
                        .collect::<String>()
                        .trim_end()
                        .to_string(),
                )
            });
            self.grid.push(vec![String::new(); self.w]);
            self.scrolls += 1;
        } else {
            self.r += 1;
        }
    }
    fn put(&mut self, g: &str) {
        let gw = if g.chars().all(|c| !c.is_control()) {
            g.width()
        } else {
            0
        };
        if gw == 0 {
            return;
        }
        if self.pending {
            self.c = 0;
            self.lf();
            self.pending = false;
        }
        if self.c + gw > self.w {
            self.c = 0;
            self.lf();
        }
        self.grid[self.r][self.c] = g.to_string();
        if gw == 2 && self.c + 1 < self.w {
            self.grid[self.r][self.c + 1] = "\0".to_string();
        }
        self.c += gw;
        if self.c >= self.w {
            if self.deferred {
                self.c = self.w - 1;
                self.pending = true;
            } else {
                self.c = 0;
                self.lf();
            }
        }
    }
    pub fn feed(&mut self, s: &str) {
        let mut rest = s;
        while let Some(ch) = rest.chars().next() {
            match ch {
                '\r' => {
                    self.c = 0;
                    self.pending = false;
                    rest = &rest[1..];
                }
                '\n' => {
                    self.lf();
                    self.pending = false;
                    rest = &rest[1..];
                }
                '\x1B' => {
                    let b = rest.as_bytes();
                    if b.get(1) == Some(&b'[') {
                        let end = b[2..]
                            .iter()
                            .position(|c| (0x40..=0x7E).contains(c))
                            .unwrap()
                            + 2;
                        let params = &rest[2..end];
                        let fin = b[end];
                        let n = params.parse::<usize>().unwrap_or(1).max(1);
                        match fin {
                            b'A' => {
                                self.r = self.r.saturating_sub(n);
                                self.pending = false;
                            }
                            b'C' => {
                                self.c = (self.c + n).min(self.w - 1);
                                self.pending = false;
                            }
                            b'J' if params.is_empty() => {
                                for c in self.c..self.w {
                                    self.grid[self.r][c] = String::new();
                                }
                                for r in self.r + 1..self.h {
                                    self.grid[r] = vec![String::new(); self.w];
                                }
                            }
                            _ => {}
                        }
                        rest = &rest[end + 1..];
                    } else {
                        let mut l = 1;
                        while let Some(c) = rest[l..].chars().next() {
                            l += c.len_utf8();
                            if !('\x20'..='\x2F').contains(&c) {
                                break;
                            }
                        }
                        rest = &rest[l..];
                    }
                }
                c if c.is_control() => rest = &rest[c.len_utf8()..],
                _ => {
                    let end = rest.find(|c: char| c.is_control()).unwrap_or(rest.len());
                    for g in rest[..end].graphemes(true) {
                        self.put(g);
                    }
                    rest = &rest[end..];
                }
            }
        }
    }
    pub fn row(&self, r: usize) -> String {
        self.grid[r]
            .iter()
            .map(|c| {
                if c.is_empty() {
                    " "
                } else if c == "\0" {
                    ""
                } else {
                    c.as_str()
                }
            })
            .collect::<String>()
            .trim_end()
            .to_string()
    }
}

thread_local! {
    pub static SUGGEST: std::cell::Cell<(usize, bool)> = const { std::cell::Cell::new((usize::MAX, false)) };
}

pub(crate) fn render(
    prompt: &str,
    text: &str,
    idx: usize,
    w: usize,
    max_rows: Option<usize>,
    closure: Option<ColorClosure>,
) -> (String, Metrics) {
    let mut out = Vec::new();
    let mut sbuf = String::new();
    let mut term = Terminal::new(closure, &mut sbuf, &mut out);
    let m = Metrics::from_text(prompt, text, idx, w);
    term.write_prompt(prompt).unwrap();
    let (k, search) = SUGGEST.with(|c| c.get());
    if k <= text.len() {
        let sug = Buffer::from(text);
        let b = Buffer::from(&text[..k]);
        term.show_lines(&b, Some(&sug), m, search).unwrap();
    } else {
        term.show_lines(&Buffer::from(text), None, m, false)
            .unwrap();
    }
    term.set_max_rows(max_rows);
    term.display(m, 0).unwrap();
    drop(term);
    (String::from_utf8(out).unwrap(), m)
}

/// Check full and clipped rendering of prompt+text, returns error string.
pub(crate) fn check(
    prompt: &str,
    text: &str,
    idx: usize,
    w: usize,
    h: usize,
    deferred: bool,
) -> Result<(), String> {
    check_c(prompt, text, idx, w, h, deferred, false)
}
fn mkclosure(color: bool) -> Option<ColorClosure> {
    if color {
        Some(Box::new(|s: &str| {
            s.replace('a', "\x1b[31ma\x1b[0m")
                .replace('\u{4e2d}', "\x1b[32m\u{4e2d}")
        }))
    } else {
        None
    }
}
pub(crate) fn check_c(
    prompt: &str,
    text: &str,
    idx: usize,
    w: usize,
    h: usize,
    deferred: bool,
    color: bool,
) -> Result<(), String> {
    let (full, m) = render(prompt, text, idx, w, None, mkclosure(color));
    let mut fs = Scr::new(w, 400, deferred);
    fs.feed(&full);
    let (cr, cc) = m.cursor_rc();
    if (fs.r, fs.c) != (cr, cc) {
        return Err(format!(
            "full: cursor {:?} expected {:?} out {:?}",
            (fs.r, fs.c),
            (cr, cc),
            full
        ));
    }
    let exp_rows = oracle(prompt, text, w);
    for (i, e) in exp_rows.iter().enumerate() {
        if &fs.row(i) != e {
            return Err(format!(
                "full row {i} {:?} expected {e:?} out {full:?}",
                fs.row(i)
            ));
        }
    }
    if !fs.row(exp_rows.len()).is_empty() {
        return Err(format!("full extra row {:?}", fs.row(exp_rows.len())));
    }
    let total = m.num_rows();
    if total <= h {
        return Ok(());
    }
    let (clip, _) = render(prompt, text, idx, w, Some(h), mkclosure(color));
    let mut cs = Scr::new(w, h, deferred);
    cs.feed(&clip);
    if cs.scrolls > 0 {
        return Err(format!("clip scrolled {} out {:?}", cs.scrolls, clip));
    }
    if cs.r > cr {
        return Err(format!("clip cursor row {} > {}", cs.r, cr));
    }
    let top = cr - cs.r;
    if cs.c != cc {
        return Err(format!(
            "clip cursor col {} expected {} out {:?}",
            cs.c, cc, clip
        ));
    }
    let rows = h - 1;
    for i in 0..rows {
        let exp = fs.row(top + i);
        let got = cs.row(i);
        if exp != got {
            return Err(format!(
                "clip row {i} (top {top}) {got:?} expected {exp:?} out {clip:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn random_display() {
    let prompts = [
        "$ ",
        "",
        "\x1b[31m>\x1b[0m ",
        "\u{4e2d}> ",
        "ppppppppppppp",
        "a\t>",
        "\u{1f980}\u{1f980}\u{1f980}",
    ];
    let alpha = [
        "a",
        "b",
        "\u{4e2d}",
        "\n",
        "\t",
        "e\u{301}",
        "c",
        "d",
        "\n",
        "x",
        "\u{200b}",
        "\r\n",
        "\u{1f980}",
        "a",
    ];
    let mut seed = 99_u64;
    let mut rand = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n.max(1)
    };
    let mut fails = Vec::new();
    for _ in 0..4000 {
        let w = 1 + rand(10);
        let color = rand(2) == 0;
        let h = 2 + rand(5);
        let prompt = prompts[rand(prompts.len())];
        let len = rand(40);
        let text: String = (0..len)
            .map(|_| alpha[rand(alpha.len())])
            .filter(|g| w > 1 || (*g != "\u{4e2d}" && *g != "\u{1f980}"))
            .collect();
        if w == 1 && prompt.contains(['\u{4e2d}', '\u{1f980}']) {
            continue;
        }
        let n = text.graphemes(true).count();
        let idx = rand(n + 1);
        let gi: Vec<usize> = text
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
            .collect();
        let mode = rand(3);
        let k = if mode == 0 {
            usize::MAX
        } else {
            gi[rand(gi.len())]
        };
        let search = mode == 2;
        SUGGEST.with(|c| c.set((k, search)));
        for deferred in [true, false] {
            if w == 1 && !deferred {
                continue;
            }
            if let Err(e) = check_c(prompt, &text, idx, w, h, deferred, color) {
                fails.push(format!(
                    "k {k} search {search} prompt {prompt:?} text {text:?} idx {idx} w {w} h {h} deferred {deferred} color {color}: {e}"
                ));
            }
        }
    }
    let n = fails.len();
    fails.sort_by_key(|f| f.len());
    for f in fails.iter().take(15) {
        eprintln!("{f}");
    }
    assert_eq!(n, 0);
}

pub(crate) fn oracle(prompt: &str, text: &str, w: usize) -> Vec<String> {
    let p = crate::util::remove_codes(prompt).replace('\t', "    ");
    let pw = crate::util::text_width(&p);
    let mut rows: Vec<Vec<String>> = vec![vec![]];
    let mut col = 0;
    let put = |rows: &mut Vec<Vec<String>>, col: &mut usize, g: &str| {
        let gw = if g.chars().all(|c| !c.is_control()) {
            g.width()
        } else {
            0
        };
        if gw == 0 {
            return;
        }
        if *col + gw > w && *col > 0 {
            rows.push(vec![]);
            *col = 0;
        }
        let r = rows.last_mut().unwrap();
        while r.len() < *col {
            r.push(" ".into());
        }
        r.push(g.to_string());
        if gw == 2 {
            r.push(String::new());
        }
        *col += gw;
    };
    for g in p.graphemes(true) {
        put(&mut rows, &mut col, g);
    }
    for g in text.graphemes(true) {
        if g == "\n" || g == "\r\n" {
            rows.push(vec![]);
            col = pw.min(w - 1);
        } else if g == "\t" {
            for _ in 0..4 {
                put(&mut rows, &mut col, " ");
            }
        } else {
            put(&mut rows, &mut col, g);
        }
    }
    rows.into_iter()
        .map(|r| r.concat().trim_end().to_string())
        .collect()
}

#[test]
fn clip_esc_paren_b() {
    // tput sgr0 style reset in the prompt, buffer taller than the screen.
    let prompt = "\x1b[1m$\x1b(B\x1b[m ";
    let text = (0..10)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let (clip, _) = render(prompt, &text, 29, 20, Some(4), None);
    assert!(clip.contains("\x1b(B"), "{clip:?}");
}

#[test]
fn clip_esc_paren_b_layout() {
    // Prompt row in the window: Clip counts the B of ESC ( B as a column.
    let mut bad = vec![];
    for w in 3..8 {
        for idx in 0..14 {
            for text in [
                "abcdefgh\n1\n2\n3\n4\n5",
                "\n\nd",
                "abc\n\nd\nxyzw",
                "ab\ncd\nef\ngh",
            ] {
                if let Err(e) = check("\x1b(B$ ", text, idx, w, 3, true) {
                    bad.push(format!("w {w} idx {idx} {text:?}: {e}"));
                }
            }
        }
    }
    bad.sort_by_key(|b| b.len());
    assert!(bad.is_empty(), "{}", bad[..3.min(bad.len())].join("\n"));
}

pub(crate) struct Shared(pub std::rc::Rc<std::cell::RefCell<Vec<u8>>>);
impl std::io::Write for Shared {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn take(out: &std::rc::Rc<std::cell::RefCell<Vec<u8>>>, consumed: &mut usize) -> String {
    let data = out.borrow()[*consumed..].to_vec();
    *consumed += data.len();
    String::from_utf8(data).unwrap()
}

#[test]
fn editor_random() {
    use crate::{DefaultEditorRules, Editor, History, Prompt};
    let prompts = [
        "$ ",
        "\x1b[31m>\x1b[0m ",
        "\u{4e2d}> ",
        "ppppppppppppp",
        "a\t>",
        "",
    ];
    let alpha = [
        "a",
        "b",
        "\u{4e2d}",
        "\n",
        "\t",
        "e\u{301}",
        "c",
        "\n",
        "x",
        "\u{1f980}",
    ];
    let mut seed = 7_u64;
    let mut rand = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n.max(1)
    };
    let mut fails = Vec::new();
    for trial in 0..80 {
        let w = 2 + rand(12);
        let h = 2 + rand(6);
        let deferred = rand(2) == 0;
        let prompt = prompts[rand(prompts.len())];
        if crate::util::last_prompt_line_width(prompt) >= w {
            continue;
        }
        crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(Some((w, h))));
        let out = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut shared = Shared(out.clone());
        let mut history = History::new();
        let mut sbuf = String::new();
        let rules = DefaultEditorRules::default();
        let mut ed = Editor::new(
            &mut shared,
            Prompt::from(prompt),
            None,
            &mut history,
            &mut sbuf,
            &rules,
        )
        .unwrap();
        let mut consumed = 0;
        let mut scr = Scr::new(w, h, deferred);
        // Skip make_prompt's ⏎ line.
        let init = take(&out, &mut consumed);
        let k = init.find("\r \r").unwrap() + 3;
        scr.feed(&init[k..]);
        for step in 0..100 {
            let len = ed.current_buffer().num_graphemes();
            match rand(5) {
                0 | 1 => {
                    let n = rand(8);
                    let s: String = (0..n).map(|_| alpha[rand(alpha.len())]).collect();
                    ed.insert_str_after_cursor(&s).unwrap();
                }
                2 => ed.delete_before_cursor().unwrap(),
                _ => ed.move_cursor_to(rand(len + 1)).unwrap(),
            }
            scr.feed(&take(&out, &mut consumed));
            let text = ed.current_buffer().to_string();
            let m = Metrics::from_text(prompt, &text, ed.cursor(), w);
            let (cr, cc) = m.cursor_rc();
            let rows = oracle(prompt, &text, w);
            let ctx = format!(
                "trial {trial} step {step} w {w} h {h} deferred {deferred} prompt {prompt:?} text {text:?} cursor {}",
                ed.cursor()
            );
            if scr.c != cc || scr.r > cr {
                fails.push(format!(
                    "{ctx}: cursor {:?} expected {:?}",
                    (scr.r, scr.c),
                    (cr, cc)
                ));
                break;
            }
            let top = cr - scr.r;
            let mut bad = None;
            for i in 0..h {
                let exp = rows.get(top + i).cloned().unwrap_or_default();
                let got = scr.row(i);
                if got != exp && !(got.is_empty() && i > scr.r) {
                    bad = Some(format!("row {i} {got:?} expected {exp:?}"));
                    break;
                }
            }
            if let Some(b) = bad {
                fails.push(format!("{ctx}: {b}"));
                break;
            }
        }
    }
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(None));
    fails.sort_by_key(|f| f.len());
    for f in fails.iter().take(10) {
        eprintln!("{f}");
    }
    assert_eq!(fails.len(), 0);
}

#[test]
fn finish_line_tall() {
    use crate::{DefaultEditorRules, Editor, History, Prompt};
    let (w, h) = (20, 6);
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(Some((w, h))));
    let out = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut shared = Shared(out.clone());
    let mut history = History::new();
    let mut sbuf = String::new();
    let rules = DefaultEditorRules::default();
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
    let mut scr = Scr::new(w, h, true);
    let init = take(&out, &mut consumed);
    let k = init.find("\r \r").unwrap() + 3;
    scr.feed(&init[k..]);
    let text: String = (0..12)
        .map(|i| format!("line{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    ed.insert_pasted(&text).unwrap();
    ed.move_cursor_to(30).unwrap();
    ed.move_cursor_to(3).unwrap();
    ed.move_cursor_to(50).unwrap();
    ed.finish_line().unwrap();
    scr.feed(&take(&out, &mut consumed));
    let mut all = BACK.with(|b| b.borrow().clone());
    all.extend((0..h).map(|r| scr.row(r)));
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(None));
    let (rows, _) = (oracle("$ ", &text, w), 0);
    let joined = all.join("|");
    assert!(joined.starts_with(&rows.join("|")), "{all:?}");
}

#[test]
fn clipped_with_completions_two_rows() {
    // A 2 row terminal, the buffer is taller: a completion row would leave one
    // row for the line and no spare row (the screen scrolled).
    use crate::{BasicCompleter, DefaultEditorRules, Editor, History, Prompt};
    let (w, h) = (5, 2);
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(Some((w, h))));
    let out = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut shared = Shared(out.clone());
    let mut history = History::new();
    let mut sbuf = String::new();
    let rules = DefaultEditorRules::default();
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
    let mut scr = Scr::new(w, h, true);
    scr.feed(&take(&out, &mut consumed));
    ed.insert_pasted("abc\nd\ne").unwrap();
    ed.move_cursor_to(3).unwrap();
    let mut c = BasicCompleter::new(vec!["abcx", "abcy"]);
    // Shows the list.
    ed.complete(&mut c).unwrap();
    scr.feed(&take(&out, &mut consumed));
    crate::util::TEST_TERMINAL_SIZE.with(|s| s.set(None));
    assert_eq!(scr.scrolls, 0);
}

#[test]
fn clear_screen_multi_line_prompt() {
    // Clearing the screen (Ctrl-L) shows all the lines of the prompt (they
    // were only written when the line started).
    use crate::{DefaultEditorRules, Editor, History, Prompt};
    let out = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut shared = Shared(out.clone());
    let mut history = History::new();
    let mut sbuf = String::new();
    let rules = DefaultEditorRules::default();
    let mut ed = Editor::new(
        &mut shared,
        Prompt::from("[dir]\nmore\n$ "),
        None,
        &mut history,
        &mut sbuf,
        &rules,
    )
    .unwrap();
    let mut consumed = 0;
    take(&out, &mut consumed);
    ed.insert_str_after_cursor("ab").unwrap();
    take(&out, &mut consumed);
    ed.clear().unwrap();
    let cleared = take(&out, &mut consumed);
    let home = cleared.find("\x1B[1;1H").expect("cleared") + 6;
    let shown = crate::util::remove_codes(&cleared[home..]);
    assert!(
        shown.starts_with("[dir]\r\nmore\r\n") && shown.ends_with("$ ab\r"),
        "{cleared:?}"
    );
}
