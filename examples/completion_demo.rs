//! Example showing sl-liner's rich completions: descriptions in an aligned
//! column, an inline menu with a movable highlight, paging and clipping.
//!
//! Run with `cargo run --example completion_demo`, then:
//!
//! * press **Tab** (or **Down**) on an empty or partly-typed line to open the
//!   menu; the first candidate is highlighted in reverse video,
//! * **Down / Up** (or **Ctrl-N / Ctrl-P**) move the highlight, wrapping,
//! * **Enter** inserts the highlighted candidate *without* running the line; a
//!   **second Enter** runs it,
//! * **Esc / Ctrl-G** closes the menu without inserting,
//! * with the menu open, keep **typing** to narrow the list and **backspace** to
//!   widen it again (or type a prefix like `gi` / `--` before pressing Tab),
//! * resize the terminal (or use a narrow one) to see descriptions truncate with
//!   `>` and the list page with `[first-last of total]`.
//!
//! Type `exit` (or Ctrl-D) to quit.

use sl_liner::{Candidate, Completer, Context, Kind, Prompt};

/// One demo entry: the text inserted, plus presentation metadata.
struct Entry {
    text: &'static str,
    desc: &'static str,
    icon: &'static str,
    kind: Kind,
}

/// Enough entries to page on a typical terminal, across a few kinds, each with
/// a description so the menu uses the detailed (single-column) layout.
const ENTRIES: &[Entry] = &[
    // Commands.
    Entry {
        text: "git",
        desc: "Version control, fast and simple",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "grep",
        desc: "Pattern search in files",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "cargo",
        desc: "Rust package manager and build tool",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "docker",
        desc: "Run containers",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "kubectl",
        desc: "Talk to a Kubernetes cluster",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "npm",
        desc: "Node package manager",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "python3",
        desc: "Interpreter for Python 3",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "vim",
        desc: "Text editor",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "ssh",
        desc: "Remote login over SSH",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "curl",
        desc: "Transfer data with URLs",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "ls",
        desc: "List directory contents",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "rm",
        desc: "Remove files",
        icon: "›",
        kind: Kind::Command,
    },
    Entry {
        text: "mv",
        desc: "Move or rename",
        icon: "›",
        kind: Kind::Command,
    },
    // Directories (trailing separator, as a file completer would produce).
    Entry {
        text: "src/",
        desc: "Source code",
        icon: "▸",
        kind: Kind::Dir,
    },
    Entry {
        text: "docs/",
        desc: "Documentation",
        icon: "▸",
        kind: Kind::Dir,
    },
    Entry {
        text: "target/",
        desc: "Build output",
        icon: "▸",
        kind: Kind::Dir,
    },
    Entry {
        text: "scripts/",
        desc: "Helper scripts",
        icon: "▸",
        kind: Kind::Dir,
    },
    Entry {
        text: "node_modules/",
        desc: "Installed packages",
        icon: "▸",
        kind: Kind::Dir,
    },
    // Files.
    Entry {
        text: "notes.txt",
        desc: "Daily notes",
        icon: "•",
        kind: Kind::File,
    },
    Entry {
        text: "Cargo.toml",
        desc: "Rust manifest",
        icon: "•",
        kind: Kind::File,
    },
    Entry {
        text: "README.md",
        desc: "Project overview",
        icon: "•",
        kind: Kind::File,
    },
    Entry {
        text: "config.yaml",
        desc: "Application config",
        icon: "•",
        kind: Kind::File,
    },
    Entry {
        text: "Makefile",
        desc: "Build rules",
        icon: "•",
        kind: Kind::File,
    },
    // Options.
    Entry {
        text: "--help",
        desc: "Show this help",
        icon: "»",
        kind: Kind::Option,
    },
    Entry {
        text: "--version",
        desc: "Print the version",
        icon: "»",
        kind: Kind::Option,
    },
    Entry {
        text: "--verbose",
        desc: "Produce more output",
        icon: "»",
        kind: Kind::Option,
    },
    Entry {
        text: "--dry-run",
        desc: "Show what would happen",
        icon: "»",
        kind: Kind::Option,
    },
    // A few other kinds.
    Entry {
        text: "localhost",
        desc: "This machine",
        icon: "◆",
        kind: Kind::Hostname,
    },
    Entry {
        text: "root",
        desc: "Administrator account",
        icon: "●",
        kind: Kind::User,
    },
    Entry {
        text: "SIGINT",
        desc: "Interrupt (Ctrl-C)",
        icon: "★",
        kind: Kind::Signal,
    },
    Entry {
        text: "for",
        desc: "Loop over items",
        icon: "⚑",
        kind: Kind::Keyword,
    },
    Entry {
        text: "$HOME",
        desc: "Home directory variable",
        icon: "λ",
        kind: Kind::Variable,
    },
];

/// Completes the demo entries by prefix (case-insensitive), each carrying a
/// description and an icon so the menu shows the detailed layout.
struct DemoCompleter;

impl Completer for DemoCompleter {
    fn completions(&mut self, start: &str) -> Vec<Candidate> {
        let start = start.to_lowercase();
        ENTRIES
            .iter()
            .filter(|e| e.text.to_lowercase().starts_with(&start))
            .map(|e| Candidate {
                text: e.text.to_string(),
                desc: Some(e.desc.to_string()),
                icon: Some(e.icon.to_string()),
                kind: Some(e.kind.clone()),
                group: None,
            })
            .collect()
    }
}

fn main() {
    let mut con = Context::new();
    con.set_completer(Box::new(DemoCompleter));

    println!(
        "completion demo — Tab to open the menu, type to filter, Enter to accept, Enter again to run."
    );
    println!("Backspace widens the list; resize to see paging/clipping; `exit` to quit.\n");

    loop {
        let res = con.read_line(Prompt::from("demo> "), None);
        match res {
            Ok(line) => {
                let s = line.as_str();
                if s == "exit" {
                    break;
                }
                println!("ENTERED: [{}]", s);
            }
            Err(e) => match e.kind() {
                std::io::ErrorKind::Interrupted => {}
                std::io::ErrorKind::UnexpectedEof => break,
                _ => {
                    eprintln!("error: {:?}", e);
                    break;
                }
            },
        }
    }
}
