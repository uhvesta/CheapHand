//! What a chat has to do with the todo tree.

use super::{Chat, Effect};
use crate::entry::Body;
use crate::todo::TodoWish;

impl Chat {
    /// `/todo`: the list, or something of this chat for it.
    pub(super) fn name_todo(&mut self, rest: &str) {
        let (word, more) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let session = self.session.clone();
        let wish = match (word, more.trim()) {
            ("", _) => TodoWish::Show,
            ("add", "") => return self.error("Say what is to be done: /todo add TITLE."),
            ("add", title) => TodoWish::Add(title.to_owned()),
            ("this" | "items", "") if !self.has_talk() => {
                return self.flash("Say something here first.");
            }
            ("this", "") if self.is_beside() => {
                return self
                    .flash("This is a chat beside a session. /todo this is for the session.");
            }
            ("this", "") => TodoWish::This(session),
            ("items", "") => TodoWish::Propose(session),
            _ => {
                return self.error(
                    "/todo shows the list. /todo add TITLE puts something on it, /todo this puts this chat on it, and /todo items has the agent propose what was worked out here.",
                );
            }
        };
        self.effects.push(Effect::Todo(wish));
    }

    /// Opens the chat of an item. The one that is here goes on by itself if it is at work.
    pub fn open_item(&mut self, id: u64) {
        if self.busy || !self.questions.is_empty() {
            self.leave_session();
        }
        let mut o = self.opening.clone();
        o.todo = id;
        self.under.clear();
        self.first = Some(o);
        self.open("");
        // It may have been talked in before.
        self.entries.retain(|e| !matches!(e.body, Body::Hello));
    }
}
