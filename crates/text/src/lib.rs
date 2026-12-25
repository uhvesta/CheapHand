//! Small text helpers shared by the agent and its front ends.

mod files;
mod images;
mod partial;
mod words;

pub use files::match_files;
pub use images::{dropped_image, image_word, images_in, is_image};
pub use partial::{Partial, Piece, Said};
pub use words::{
    count, credits, cut, cut_bytes, duration, first_line, one_line, plural, span, tilde,
};
