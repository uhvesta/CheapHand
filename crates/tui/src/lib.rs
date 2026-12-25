//! The terminal front end: a window over the client of the local server.

mod app;
mod below;
mod blocks;
mod clipboard;
mod editor;
mod keys;
mod line;
mod markdown;
mod notify;
mod said;
mod screen;
mod select;
mod status;
#[cfg(test)]
mod tests;
mod theme;
mod vim;

pub use app::{CantShow, Start, run};
