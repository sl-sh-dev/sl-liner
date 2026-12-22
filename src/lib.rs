#![doc = include_str!("../README.md")]

mod event;
pub use event::*;

mod editor;
pub use editor::*;

mod complete;
pub use complete::*;

mod context;
pub use context::*;

mod buffer;
pub use buffer::*;

mod terminal;
use terminal::*;

mod history;
pub use history::*;

pub mod keymap;
pub use keymap::*;

pub mod prompt;
pub use prompt::*;

pub mod cursor;
mod util;
pub use cursor::*;

pub mod editor_rules;
pub use editor_rules::*;

mod grapheme_iter;
pub use grapheme_iter::GraphemeIter;
#[cfg(test)]
mod test;
#[cfg(test)]
mod test_display;
#[cfg(test)]
mod test_embed;
#[cfg(test)]
mod test_multiline;
#[cfg(test)]
mod test_vim;
