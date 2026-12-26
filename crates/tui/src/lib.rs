//! The terminal front end: a window over the client of the local server.

mod agents;
mod app;
mod below;
mod blocks;
mod both;
mod clipboard;
mod editor;
#[cfg(test)]
mod kept;
mod keys;
mod line;
mod machines;
mod markdown;
mod notify;
mod pair;
mod panel;
mod peek;
mod screen;
mod select;
mod sheet;
mod status;
mod table;
#[cfg(test)]
mod tests;
mod theme;
mod tree;
mod vim;

pub use app::{CantShow, Left, Start, run};
pub use cheaphand_view::clean;
