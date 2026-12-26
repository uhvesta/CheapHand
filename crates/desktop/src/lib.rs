//! The desktop window.

// What gpui's own macros write names it by its first name.
extern crate gpui_kit as gpui;

pub mod aside;
pub mod beside;
pub mod carry;
pub mod changes;
pub mod desk;
pub mod drafts;
mod finds;
pub mod intents;
pub mod keys;
pub mod live;
pub mod look;
pub mod machines;
pub mod marks;
pub mod parts;
pub mod screen;

pub mod shell;
pub mod shells;
pub mod start;
pub mod subs;
pub mod tree;
pub mod world;

pub use cheaphand_view::{doc as editor, pair};
