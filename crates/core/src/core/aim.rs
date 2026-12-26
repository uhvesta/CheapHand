//! The intent that a session has in the tree of them. The server writes down how it stands before
//! each message, and the agent hears it when it is different.

use std::fs;
use std::path::{Path, PathBuf};

use super::Core;
use super::intent::block;
use crate::store::session_dir;

/// What a line at the top of the file says of a draft, of one that says what done means already, and of
/// one that an agent works on.
pub const DRAFT: &str = "State: draft";
pub const WRITTEN: &str = "State: draft, written down";
pub const BEGUN: &str = "State: ready";

/// What the agent is told of either. What isn't said here is said by whoever begins it.
const FIND_OUT: &str = "This session has an intent in the user's tree of sessions, and it is a draft. Here the user finds out with you what there is to know about it, before anything is built. Once they think that it is enough, they start the skill intent, or lay-out, which writes it down. Until then write none, build nothing, and change files only if they ask for that.";
const HOLD: &str = "This session has an intent in the user's tree of sessions. It is still a draft, so build nothing before they mark it as ready, and change files only if they ask for that. They may go on finding things out with you here, and the skill intent brings it up to date.";
const WORK: &str = "The intent of this session is ready. Once you are asked to, work on it until all of what done means holds, and say how far you are with the tool progress as you go. The folder you are in is this session's own: fetch into it what you need.";

/// The file with the intent of the session `id`.
pub fn aim_path(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("intent.md")
}

/// The file with what was said in the session above it.
pub fn above_path(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("above.md")
}

/// How it stands, by its first line.
fn state(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

impl Core {
    pub(super) fn word_of_aim(&mut self) -> Option<String> {
        let now = fs::read_to_string(aim_path(&self.opts.home, &self.session)).ok()?;
        let now = now.trim();
        let was = self.told_intent.replace(now.to_owned());
        let was = was.unwrap_or_default();
        if was == now {
            return None;
        }
        let head = match state(now) {
            s if s == state(&was) => "The intent of this session is like this now:",
            DRAFT => FIND_OUT,
            WRITTEN => HOLD,
            BEGUN => WORK,
            _ => "The intent of this session:",
        };
        Some(format!("{head}\n{}", block(now)))
    }
}
