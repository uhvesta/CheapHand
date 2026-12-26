//! The chat in which an item of the todo tree is planned. The server writes down how the item stands
//! before each message, and the agent hears it when it is different.

use std::fs;
use std::path::{Path, PathBuf};

use super::Core;
use super::intent::{ORIENTED, said_path};
use crate::store::session_dir;

/// The file with the item that is planned in the chat `id`.
pub fn item_path(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("item.md")
}

impl Core {
    pub(super) fn word_of_item(&mut self) -> Option<String> {
        let item = fs::read_to_string(item_path(&self.opts.home, &self.session));
        let item = item.unwrap_or_default().trim().to_owned();
        if std::mem::replace(&mut self.oriented, true) {
            if self.told_intent.as_ref() == Some(&item) {
                return None;
            }
            let text = format!("The item is like this now:\n\n{item}");
            self.told_intent = Some(item);
            return Some(text);
        }
        let mut text = format!(
            "{ORIENTED} an item of the user's todo tree, which agents work through later. The two of you work out here what it is: how somebody sees that it is done, and the smaller items that it falls into, where it is more than one agent should do at once. Ask one short question at a time, and read what tells you more before you do. Once you know that much, and each time it changes, show it with the tool propose: only what the user said or agreed to and what the code shows. Don't do the work itself, and change no files. Nothing goes into the tree before the user takes it.\n\n{item}"
        );
        let said = said_path(&self.opts.home, &self.session);
        if said.exists() {
            text.push_str(&format!(
                "\n\nIt comes from a conversation of the user's, which is in {}. Read what you need of it.",
                said.display()
            ));
        }
        self.told_intent = Some(item);
        Some(text)
    }
}
