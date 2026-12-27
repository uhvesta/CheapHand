//! Small text helpers shared by the agent and its front ends.

mod files;
mod images;
mod partial;
mod pastes;
mod summary;
mod words;

pub use files::match_files;
pub use images::{dropped_image, dropped_images, file_word, image_word, images_in, is_image};
pub use partial::{Partial, Piece, Said};
pub use pastes::{
    FROM_CLIPBOARD, LONG_PASTE, Passage, Paste, Pasted, Pastes, change_pastes, has_pastes,
    lines_of, next_paste, passages, paste_block, paste_in_file, paste_label, plain_message,
    recount_pastes, without_pastes, without_paths,
};
pub use summary::read_summary;
pub use words::{
    ago, bytes, count, credits, cut, cut_bytes, duration, first_line, one_line, plain_rule, plural,
    span, tilde,
};
