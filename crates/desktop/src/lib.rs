//! The desktop window.

// What gpui's own macros write names it by its first name.
extern crate gpui_kit as gpui;

pub mod aside;
pub mod beside;
pub mod changes;
pub mod desk;
pub mod editor;
pub mod live;
pub mod look;
pub mod notes;
pub mod pair;
#[cfg(feature = "review-base")]
pub mod parts;
pub mod screen;
pub mod shell;
pub mod shells;
pub mod start;
pub mod tree;
pub mod world;
