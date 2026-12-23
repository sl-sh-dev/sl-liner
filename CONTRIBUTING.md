# Contributing to sl-liner

Anyone is welcome to contribute to sl-liner.

Before starting work on something, you should make an issue if there isn't one
already, and say you will work on it.

## Pull Request Checklist

- if your branch does not merge cleanly with master, rebase your branch
- run `cargo fmt`
- `cargo clippy --all-targets` has no warnings
- make sure tests pass (`cargo test`), add tests for bug fixes and new features
- keep the minimum supported Rust version (`rust-version` in `Cargo.toml`)
  building, CI checks it
- note user visible changes in `CHANGELOG.md`
