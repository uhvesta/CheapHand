//! What a front end shows and does, whatever it is drawn with: the conversation, what waits for the
//! user, the lists to pick from and the slash commands. It does no I/O. What the server says and
//! what the user does go into a [`Chat`], and what is to be done about it comes out as [`Effect`]s.

mod brief;
mod chat;
mod code;
mod commands;
pub mod doc;
mod entry;
mod find;
mod history;
mod intent;
pub mod intents;
mod menu;
pub mod pair;
pub mod settings;
mod show;
mod spending;

pub use brief::{Brief, Piece, steps_of};
pub use chat::{
    Chat, EPOCH, Effect, Goal, Leaving, Next, Notice, NoticeKind, Shell, Usage, Waiting, When,
    Which, app_link, in_use, since,
};
pub use code::{DiffPainter, MOST_CODE, Painted, Painter, Token, guess, highlight, lang_of};
pub use commands::{APP_THERE, Builtin, builtins};
pub use entry::{Body, Call, CallState, Entry, Made, Pill, Shown, Step, SubAgent, Summed};
pub use find::{Found, has_words};
pub use history::History;
pub use intent::{Intent, Side, Wanted, side_wanted};
pub use menu::{
    HERE, Item, Keys, MachineWish, Menu, OURS, Pick, Row, SessionTable, Sort, is_id, key_items,
};
pub use show::{clean, code_blocks, lines_of, plain_command, plain_text, tail_lines};
pub use spending::{Spent, Table, turn_line};

pub use chat::ask::Ask;
pub use chat::carry::{CarryPick, CarryWish, Target};
pub use chat::form::Form;
pub use chat::kinds::{KindPick, KindWish, kind_called, kind_tools, kind_where};
pub use chat::questions::{Asked, Choice, HELD, SETTLED, Subject};
pub use chat::trail::Trail;
pub use chat::work::of_agent;
