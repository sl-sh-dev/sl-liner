# sl-liner ![Rust](https://github.com/sl-sh-dev/sl-liner/workflows/Rust/badge.svg?branch=master)

A Rust library offering readline-like functionality.

This was forked from [liner](https://gitlab.redox-os.org/redox-os/liner).  It
has some changes to history (non-duplicating and context sensitive by default,
can be shared between processes) and it supports Windows (10 or later, with an
ANSI escape capable console) by using
[sl-console](https://github.com/sl-sh-dev/sl-console).

See [CONTRIBUTING.md](CONTRIBUTING.md) and the [CHANGELOG](CHANGELOG.md).

## Features

- [x] Autosuggestions (from history)
- [x] Emacs and Vi keybindings
- [x] Multi-line editing
- [x] History, optionally shared through a history file
- [x] Basic and filename completions
- [x] Incremental history search (Ctrl-R/Ctrl-S)
- [x] Syntax highlighting with a callback
- [x] Bracketed paste (pasted text is not taken as commands)
- [ ] Remappable keybindings

The minimum supported Rust version is 1.97.

## Basic Usage

In `Cargo.toml`:

```toml
[dependencies]
sl-liner = { git = "https://github.com/sl-sh-dev/sl-liner" }
```

In `src/main.rs`:

```rust,no_run
use std::io;

use sl_liner::{Context, Prompt};

fn main() {
    let mut con = Context::new();

    loop {
        // The second argument is an optional closure to colorize the line.
        match con.read_line(Prompt::from("[prompt]$ "), None) {
            Ok(line) => {
                if line.is_empty() {
                    continue;
                }
                println!("Entered: {}", line);
                con.history.push(line).unwrap();
            }
            // Ctrl-C
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            // Ctrl-D (on an empty line) or end of input
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(err) => {
                eprintln!("Error: {}", err);
                break;
            }
        }
    }
}
```

Use `Context::set_keymap` to switch to Vi keybindings
(`Box::new(sl_liner::keymap::Vi::new())`), `Context::set_completer` for
completions (for instance `FilenameCompleter`) and
`History::set_file_name_and_load_history` to save history to a file.

**See [examples/dodo_prompt.rs](examples/dodo_prompt.rs) for a more
sophisticated example** (`cargo run --example dodo_prompt -- <history file>`).

## License

MIT licensed. See the `LICENSE` file.
