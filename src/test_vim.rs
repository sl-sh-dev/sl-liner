//! Differential test of the vi keymap against Neovim: random commands on
//! random multi-line buffers are run in both and the text, cursor and mode
//! compared after every command.  Needs `nvim`, run with
//! `cargo test --lib vi_matches_nvim -- --ignored --nocapture`
//! (`VIM_CASES`, `VIM_SEED` and `VIM_SHOW` change the number of cases, the
//! seed and how many differences are shown, `VIM_CASE` runs one case, see
//! below).  The known differences are left out (see `known_difference`).
//! Neovim empties the register when a c changes nothing (vim does not), the
//! register is put back then.
use crate::{
    Buffer, Candidate, Completer, DefaultEditorRules, Editor, History, KeyMap, Prompt, keymap,
};
use sl_console::event::{Key, KeyCode, KeyMod};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::process::Command;
use unicode_segmentation::UnicodeSegmentation;

/// Graphemes in s (liner's positions).
fn glen(s: &str) -> usize {
    s.graphemes(true).count()
}

/// The byte offset of grapheme i of s (Neovim's positions).
fn gbyte(s: &str, i: usize) -> usize {
    s.grapheme_indices(true).nth(i).map_or(s.len(), |(b, _)| b)
}

struct NoComp;
impl Completer for NoComp {
    fn completions(&mut self, _start: &str) -> Vec<Candidate> {
        vec![]
    }
}

const ESC: char = '\x1B';
/// Ctrl-R (redo).
const REDO: char = '\x12';
/// Enter in insert mode, a newline (Alt-Enter in liner).
const NL: char = '\r';
/// Before the text typed by a change or insert: if the command did not start
/// insert mode (c with a motion that failed) the text is not typed (vim runs
/// it as normal mode commands, some liner does not have).
const TEXT: char = '\u{1}';

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % n.max(1)
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

struct Case {
    lines: Vec<String>,
    row: usize,
    // (in graphemes)
    col: usize,
    cmds: Vec<String>,
}

/// State after a command: text, cursor (grapheme index), normal mode.
#[derive(Debug, PartialEq, Eq, Clone)]
struct State {
    text: String,
    cursor: usize,
    normal: bool,
}

fn gen_case(rng: &mut Rng) -> Case {
    const WORDS: &[&str] = &["ab", "cd", "a", "x.y", "(ab)", "ee", "b.", "abc"];
    // wide, combining and other non-ASCII chars, and tabs
    const WIDE: &[&str] = &["é", "e\u{301}a", "日本", "ä.ö", "(日)", "😀", "a\tb", "\t"];
    let mut lines = Vec::new();
    for _ in 0..1 + rng.below(4) {
        let mut line = String::new();
        if rng.below(4) == 0 {
            line.push_str(&" ".repeat(1 + rng.below(2)));
        }
        for i in 0..rng.below(4) {
            if i > 0 {
                line.push_str(if rng.below(5) == 0 { "  " } else { " " });
            }
            line.push_str(if rng.below(3) == 0 {
                rng.pick(WIDE)
            } else {
                rng.pick(WORDS)
            });
        }
        if rng.below(6) == 0 {
            line.push(' ');
        }
        lines.push(line);
    }
    let row = rng.below(lines.len());
    let col = rng.below(glen(&lines[row]).max(1));
    // Neovim keeps what . and ; repeat from the case before, only use them
    // after a change and a find.
    let mut cmds: Vec<String> = Vec::new();
    let (mut changed, mut found) = (false, false);
    let n = 1 + rng.below(8);
    while cmds.len() < n {
        let cmd = gen_cmd(rng);
        let name = cmd.trim_start_matches(|c: char| c.is_ascii_digit());
        if (name == "." && !changed) || ((name == ";" || name == ",") && !found) {
            continue;
        }
        found |= name.len() >= 2 && "ftFT".contains(&name[..1]) || name.contains(['f', 't']);
        changed |=
            !(is_motion(name) || name.starts_with('y') || name == "u" || name == REDO.to_string());
        cmds.push(cmd);
    }
    Case {
        lines,
        row,
        col,
        cmds,
    }
}

/// A motion (no change).
fn is_motion(cmd: &str) -> bool {
    matches!(
        cmd,
        "h" | "l" | "j" | "k" | "w" | "b" | "e" | "W" | "B" | "E" | "0" | "^" | "$" | ";" | ","
    ) || (cmd.chars().count() == 2 && "ftFT".contains(&cmd[..1]))
}

fn gen_text(rng: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..1 + rng.below(3) {
        s.push_str(rng.pick(&["x", "y", " ", "z", "x", "y", "ü", "日"]));
    }
    if rng.below(5) == 0 {
        s.push(NL);
        s.push_str(rng.pick(&["q", "", " w"]));
    }
    s.push(ESC);
    format!("{TEXT}{s}")
}

fn gen_cmd(rng: &mut Rng) -> String {
    let ch = |rng: &mut Rng| {
        rng.pick(&["a", "b", ".", "(", ")", "x", " ", "c", "日", "é", "\t"])
            .to_string()
    };
    let count = |rng: &mut Rng| {
        if rng.below(4) == 0 {
            rng.pick(&["2", "3"]).to_string()
        } else {
            String::new()
        }
    };
    match rng.below(20) {
        0..=5 => {
            // motions
            let m = rng.pick(&[
                "h", "l", "j", "k", "w", "b", "e", "W", "B", "E", "0", "^", "$", ";", ",",
            ]);
            let c = if matches!(m, "h" | "l" | "w" | "b" | "e" | "j" | "k") {
                count(rng)
            } else {
                String::new()
            };
            format!("{c}{m}")
        }
        6 => format!("{}{}", rng.pick(&["f", "t", "F", "T"]), ch(rng)),
        7..=10 => {
            // operators
            let op = rng.pick(&["d", "d", "y", "c"]);
            let motion = match rng.below(9) {
                0 => format!("f{}", ch(rng)),
                1 => format!("t{}", ch(rng)),
                2 => rng.pick(&["iw", "aw", "i(", "a("]).to_string(),
                3 => op.to_string(),
                _ => {
                    let ms: &[&str] = if op == "c" {
                        &["e", "b", "$", "0", "E", "B"]
                    } else {
                        &["w", "e", "b", "$", "0", "W", "E", "^", "l", "h"]
                    };
                    rng.pick(ms).to_string()
                }
            };
            let text = if op == "c" {
                gen_text(rng)
            } else {
                String::new()
            };
            format!("{op}{motion}{text}")
        }
        11..=13 => {
            // inserts
            let i = rng.pick(&["i", "a", "I", "A", "o", "O", "C", "s", "S"]);
            // A count on C changes more lines in vim (not in liner).
            let c = if i == "C" { String::new() } else { count(rng) };
            format!("{c}{i}{}", gen_text(rng))
        }
        14 => format!("{}x", count(rng)),
        15 => rng.pick(&["D", "J", "~", "p", "P", "yy"]).to_string(),
        16 => format!("r{}", rng.pick(&["x", "y", "z"])),
        17 => rng.pick(&["u", "u", &REDO.to_string()]).to_string(),
        _ => format!("{}.", count(rng)),
    }
}

/// Run the case in liner, the state after each command.
fn run_liner(case: &Case) -> Vec<State> {
    let mut out = Vec::new();
    let mut history = History::new();
    let mut sbuf = String::new();
    let rules = DefaultEditorRules::default();
    let text = case.lines.join("\n");
    let mut ed = Editor::new_with_init_buffer(
        &mut out,
        Prompt::from("$ "),
        None,
        &mut history,
        &mut sbuf,
        Buffer::from(text.as_str()),
        &rules,
    )
    .unwrap();
    let mut vi = keymap::Vi::new();
    vi.init(&mut ed);
    vi.handle_key(Key::new(KeyCode::Esc), &mut ed, &mut NoComp)
        .unwrap();
    let start = start_state(case).cursor;
    ed.move_cursor_to(start).unwrap();
    let mut states = Vec::new();
    for cmd in &case.cmds {
        for c in cmd.chars() {
            let key = match c {
                TEXT if vi.is_insert_mode() => continue,
                TEXT => break,
                ESC => Key::new(KeyCode::Esc),
                REDO => Key::new_mod(KeyCode::Char('r'), KeyMod::Ctrl),
                NL => Key::new_mod(KeyCode::Char('\n'), KeyMod::Alt),
                // (Tab is Char('\t') from the console)
                c => Key::new(KeyCode::Char(c)),
            };
            vi.handle_key(key, &mut ed, &mut NoComp).unwrap();
        }
        states.push(State {
            text: ed.current_buffer().to_string(),
            cursor: ed.cursor(),
            normal: vi.is_normal_mode(),
        });
    }
    states
}

fn lua_str(s: &str) -> String {
    let mut out = String::from("\"");
    for b in s.bytes() {
        match b {
            b'"' | b'\\' => {
                out.push('\\');
                out.push(b as char);
            }
            0x20..=0x7E => out.push(b as char),
            _ => {
                let _ = write!(out, "\\{b:03}");
            }
        }
    }
    out.push('"');
    out
}

/// Run all cases in one Neovim, the states after each command of each case.
fn run_nvim(cases: &[Case]) -> Vec<Vec<State>> {
    let dir = std::env::temp_dir().join(format!("sl-liner-vim-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out_file = dir.join("out.txt");
    let mut lua = String::from(
        "vim.o.startofline = true\nvim.o.timeoutlen = 1\nvim.o.ttimeoutlen = 0\nvim.o.autoindent = false\nvim.o.smartindent = false\nvim.o.cindent = false\n\
         vim.o.whichwrap = ''\nvim.o.joinspaces = false\nvim.o.textwidth = 0\n\
         vim.o.shada = ''\nvim.o.swapfile = false\nlocal cases = {\n",
    );
    for c in cases {
        let lines: Vec<String> = c.lines.iter().map(|l| lua_str(l)).collect();
        let cmds: Vec<String> = c.cmds.iter().map(|l| lua_str(l)).collect();
        let _ = writeln!(
            lua,
            "{{lines={{{}}}, row={}, col={}, cmds={{{}}}}},",
            lines.join(","),
            c.row + 1,
            gbyte(&c.lines[c.row], c.col),
            cmds.join(",")
        );
    }
    let _ = write!(
        lua,
        "}}\nlocal out = io.open({}, 'w')\n",
        lua_str(&out_file.to_string_lossy())
    );
    lua.push_str(
        r#"
_G.go = function()
  if vim.api.nvim_get_mode().mode == 'i' then
    vim.api.nvim_feedkeys(_G.text, 'it', false)
  end
end
local check = vim.api.nvim_replace_termcodes('<Cmd>lua _G.go()<CR>', true, false, true)
for ci, c in ipairs(cases) do
  vim.bo.undolevels = -1
  vim.api.nvim_buf_set_lines(0, 0, -1, false, c.lines)
  vim.bo.undolevels = 1000
  vim.fn.setreg('"', {}, 'c')
  vim.api.nvim_win_set_cursor(0, {c.row, c.col})
  for si, k in ipairs(c.cmds) do
    local cmd, text = k:match('^([^\1]*)\1(.*)$')
    if cmd then
      -- Type the text only if the command started insert mode.
      _G.text = text
      k = cmd .. check
    end
    vim.v.errmsg = ''
    local reg, regtype = vim.fn.getreg('"'), vim.fn.getregtype('"')
    pcall(vim.api.nvim_feedkeys, k, 'xt', false)
    -- A c that changed nothing empties the register in Neovim (not vim).
    if vim.fn.getreg('"') == '' and reg ~= '' then vim.fn.setreg('"', reg, regtype) end
    -- A put from an empty register fails (liner does nothing), the case
    -- ends here.
    if vim.v.errmsg:find('E353') then break end
    local mode = vim.api.nvim_get_mode().mode
    local cur = vim.api.nvim_win_get_cursor(0)
    local lines = vim.api.nvim_buf_get_lines(0, 0, -1, false)
    local idx = cur[2]
    for i = 1, cur[1] - 1 do idx = idx + #lines[i] + 1 end
    out:write(ci - 1, '\t', si - 1, '\t', idx, '\t', mode, '\t',
              (table.concat(lines, '\n'):gsub('\n', '\\n')), '\n')
    if mode ~= 'n' then vim.api.nvim_feedkeys('\27', 'xt', false) end
  end
end
out:close()
vim.cmd('qa!')
"#,
    );
    let script = dir.join("run.lua");
    std::fs::write(&script, lua).unwrap();
    let status = Command::new("nvim")
        .args(["--headless", "--clean", "-n", "-c"])
        .arg(format!("luafile {}", script.to_string_lossy()))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("run nvim");
    assert!(status.success(), "nvim failed");
    let text = std::fs::read_to_string(&out_file).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let mut res: Vec<Vec<State>> = cases.iter().map(|_| Vec::new()).collect();
    for line in text.lines() {
        let f: Vec<&str> = line.splitn(5, '\t').collect();
        let ci: usize = f[0].parse().unwrap();
        let text = f[4].replace("\\n", "\n");
        // the byte offset to graphemes
        let byte: usize = f[2].parse().unwrap();
        let cursor = text
            .grapheme_indices(true)
            .take_while(|(b, _)| *b < byte)
            .count();
        res[ci].push(State {
            text,
            cursor,
            normal: f[3] == "n",
        });
    }
    res
}

/// Known differences (left out): j and k on text with tabs, a count on C, D, J, dd, cc and S (also by .
/// repeating them), the cursor after undo and redo (vim puts it where it was
/// before the change), undo after an operator that did nothing (Neovim), iw
/// and aw on an empty line, with a count and aw on whitespace at the end of a
/// line (vim goes on to the next line).
fn known_difference(
    case: &Case,
    i: usize,
    before: &State,
    vim: &State,
    changed: impl Fn(usize) -> bool,
) -> bool {
    let cmd = &case.cmds[i];
    let name = cmd.trim_start_matches(|c: char| c.is_ascii_digit());
    let counted = name.len() < cmd.len();
    let undo = name == "u" || name == REDO.to_string();
    if matches!(name, "j" | "k") && before.text.contains('\t') {
        // liner shows a tab as 4 spaces (vim to the next tab stop), the
        // column moving up and down differs
        return true;
    }
    if undo && (liner_text_same(case, i, vim) || vim.text == before.text) {
        // the cursor, or Neovim undid nothing: an operator that did
        // nothing (d0 at the start of a line) is a change for undo in
        // Neovim (not in vim)
        return true;
    }
    // what . repeats: the last change
    let last = (0..i).rev().find(|&j| {
        changed(j) && {
            let n = case.cmds[j].trim_start_matches(|c: char| c.is_ascii_digit());
            n != "u" && n != REDO.to_string() && n != "."
        }
    });
    let repeated = |n: &str| {
        let n = n.trim_start_matches(|c: char| c.is_ascii_digit());
        ["C", "D", "dd", "cc", "S", "d$", "c$", "J"]
            .iter()
            .any(|c| n.starts_with(c))
    };
    // (. may repeat one that changed nothing, D on an empty line)
    if counted && (repeated(name) || (name == "." && case.cmds[..i].iter().any(|c| repeated(c)))) {
        return true;
    }
    let lines: Vec<&str> = before.text.split('\n').collect();
    let (mut row, mut col) = (0, before.cursor);
    while col > glen(lines[row]) {
        col -= glen(lines[row]) + 1;
        row += 1;
    }
    let line = lines[row];
    let col = gbyte(line, col);
    // . is the command it repeats
    let name = match last {
        Some(j) if name == "." => case.cmds[j].trim_start_matches(|c: char| c.is_ascii_digit()),
        _ => name,
    };
    let word_object = name.len() > 2 && ["iw", "aw"].iter().any(|o| name[1..].starts_with(o));
    if word_object && line.is_empty() {
        return true;
    }
    if word_object && counted {
        // a count past the end of the line (vim goes on to the next line)
        return true;
    }
    word_object && name[1..].starts_with("aw") && line[col.min(line.len())..].trim().is_empty()
}

/// The text after command i in liner is vim's (only the cursor differs).
fn liner_text_same(case: &Case, i: usize, vim: &State) -> bool {
    run_liner(case).get(i).is_some_and(|l| l.text == vim.text)
}

/// The state before the first command.
fn start_state(case: &Case) -> State {
    State {
        text: case.lines.join("\n"),
        cursor: case.lines[..case.row]
            .iter()
            .map(|l| glen(l) + 1)
            .sum::<usize>()
            + case.col,
        normal: true,
    }
}

fn show(s: &str) -> String {
    s.replace(TEXT, "<T>")
        .replace(ESC, "<Esc>")
        .replace(REDO, "<C-r>")
        .replace(NL, "<CR>")
        .replace('\t', "<Tab>")
}

#[test]
#[ignore]
fn vi_matches_nvim() {
    if Command::new("nvim").arg("--version").output().is_err() {
        eprintln!("nvim not found, skipped");
        return;
    }
    let env = |k: &str, d: u64| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    let mut rng = Rng(env("VIM_SEED", 1));
    let cases: Vec<Case> = match std::env::var("VIM_CASE") {
        // One case: text|row|col|cmd|cmd... (\n, \t, <Esc>, <CR>, <C-r>, <Tab>, <T> the
        // start of the text a change types)
        Ok(one) => {
            let f: Vec<&str> = one.split('|').collect();
            let unshow = |s: &str| {
                s.replace("<T>", &TEXT.to_string())
                    .replace("<Tab>", "\t")
                    .replace("<Esc>", &ESC.to_string())
                    .replace("<CR>", &NL.to_string())
                    .replace("<C-r>", &REDO.to_string())
            };
            vec![Case {
                lines: f[0].split("\\n").map(|l| l.replace("\\t", "\t")).collect(),
                row: f[1].parse().unwrap(),
                col: f[2].parse().unwrap(),
                cmds: f[3..].iter().map(|c| unshow(c)).collect(),
            }]
        }
        Err(_) => (0..env("VIM_CASES", 3000))
            .map(|_| gen_case(&mut rng))
            .collect(),
    };
    let vims = run_nvim(&cases);
    if std::env::var("VIM_CASE").is_ok() {
        // all the states of the one case
        for (i, (l, v)) in run_liner(&cases[0]).iter().zip(&vims[0]).enumerate() {
            eprintln!(
                "  {:?}\n    liner {l:?}\n    nvim  {v:?}",
                show(&cases[0].cmds[i])
            );
        }
    }
    // First differing command of each case, grouped by that command.
    let mut diffs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (case, vim) in cases.iter().zip(&vims) {
        let liner = run_liner(case);
        let before = |j: usize| {
            if j == 0 {
                start_state(case)
            } else {
                vim[j - 1].clone()
            }
        };
        let known = |i: usize| {
            known_difference(case, i, &before(i), &vim[i], |j| {
                vim[j].text != before(j).text
            })
        };
        let undo = |i: usize| ["u", &REDO.to_string()].contains(&case.cmds[i].as_str());
        // The first difference, or a known one (what comes after it may
        // differ because of it, except after undo where it is the cursor).
        if let Some(i) =
            (0..vim.len()).find(|&i| liner.get(i) != vim.get(i) || (!undo(i) && known(i)))
        {
            if known(i) {
                continue;
            }
            let cmd = &case.cmds[i];
            // Neovim's . and ; repeat what was done before the case if
            // nothing was changed (found) in it, skip.
            let name = cmd.trim_start_matches(|c: char| c.is_ascii_digit());
            if name == "." && !(0..i).any(|j| vim[j].text != before(j).text) {
                continue;
            }
            if (name == ";" || name == ",")
                && !(0..i).any(|j| {
                    let n = case.cmds[j].trim_start_matches(|c: char| c.is_ascii_digit());
                    n.chars().count() == 2
                        && "ftFT".contains(&n[..1])
                        && vim[j].cursor != before(j).cursor
                })
            {
                continue;
            }
            let key: String = show(&cmd.replace(TEXT, ""))
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .chars()
                .take(2)
                .collect();
            diffs.entry(key).or_default().push(format!(
                "{:?} at ({},{}) cmds {:?}\n    liner {:?}\n    nvim  {:?}",
                case.lines.join("\n"),
                case.row,
                case.col,
                case.cmds[..=i].iter().map(|c| show(c)).collect::<Vec<_>>(),
                liner[i],
                vim.get(i)
            ));
        }
    }
    let shown = env("VIM_SHOW", 2) as usize;
    let mut total = 0;
    for (k, v) in &diffs {
        total += v.len();
        eprintln!("== {k:?}: {} cases", v.len());
        for d in v.iter().take(shown) {
            eprintln!("  {d}");
        }
    }
    assert_eq!(total, 0, "{total} of {} cases differ", cases.len());
}
