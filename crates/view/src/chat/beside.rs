//! What a chat beside a session does by itself: the earlier ones, another one, and the commands
//! that mean something else there.

use cheaphand_protocol::{Command, SessionEntry, item_named};
use cheaphand_text::plural;

use super::ask::origin_of;
use super::{Ask, Chat, Effect};
use crate::commands::Builtin;
use crate::intent::Side;
use crate::menu::{Item, Menu, Pick};

/// Commands that a chat beside a session has no use for.
pub(super) const OF_A_SESSION: &[&str] = &[
    "sub", "cd", "archive", "archived", "links", "unread", "detach", "quit", "machine", "move",
    "intent", "side", "btw", "agents", "profile", "trust", "goal", "pr", "pair", "todo", "inbox",
];

impl Chat {
    pub(super) fn ask_beside(&mut self, show: bool) {
        let session = self.opening.beside.clone();
        self.ask(Ask::Beside { session, show });
    }

    pub(super) fn beside_are(&mut self, mut all: Vec<SessionEntry>, show: bool) {
        all.retain(|s| s.how == self.opening.side && !s.left);
        self.others = all;
        if show {
            self.offer_earlier();
        }
    }

    fn offer_earlier(&mut self) {
        let mut items: Vec<_> = self
            .earlier()
            .map(|s| {
                let title = if s.title.is_empty() {
                    "(no title)"
                } else {
                    &s.title
                };
                let work = if s.working { "at work, " } else { "" };
                let model = self.short_name(&s.model);
                let hint = format!("{work}{}  {model}", ago(s));
                Item::new(title, hint.trim_end(), Pick::Chat(s.id.clone()))
            })
            .collect();
        let count = items.len();
        if count == 0 {
            self.seeks.clear();
            return self.flash("There are no earlier ones. /clear begins another.");
        }
        if self.has_talk() {
            items.push(Item::new(
                "Begin another",
                "/clear; this one stays",
                Pick::Command("new".into()),
            ));
            items.push(Item::new(
                "Delete this one",
                "/delete",
                Pick::Command("delete".into()),
            ));
        }
        let title = plural(count, "earlier chat");
        let mut menu = Menu::new(title, items).searched();
        for c in std::mem::take(&mut self.seeks).chars() {
            menu.seek(Some(c));
        }
        self.menu = Some(menu);
    }

    /// The commands that are about the chat itself. `false` for any other.
    pub(super) fn does_beside(&mut self, command: &str, rest: &str) -> bool {
        let own = |s: Side| self.opening.side == s.name();
        match command {
            "new" => self.begin_anew(rest),
            "resume" => {
                rest.clone_into(&mut self.seeks);
                self.ask_beside(true);
            }
            "side" if own(Side::Chat) && rest.is_empty() => self.ask_beside(true),
            "side" if own(Side::Chat) => {
                let w = self.wants_side(&format!("/side {rest}"));
                match w {
                    Some(w) if w.anew => self.begin_anew(&w.text),
                    _ => self.send(Command::Prompt {
                        text: rest.to_owned(),
                        queue: false,
                    }),
                }
            }
            "btw" if own(Side::Chat) && !rest.is_empty() => self.send(Command::Prompt {
                text: rest.to_owned(),
                queue: false,
            }),
            "intent" if self.wants_side(&format!("/intent {rest}")).is_none() => {
                self.name_intent(rest)
            }
            "intent" if own(Side::Intent) => match self.wants_side(&format!("/intent {rest}")) {
                Some(w) if w.anew => self.begin_anew(&w.text),
                _ => self.write_intent(rest),
            },
            "todo" if self.plans_item() => self.effects.push(Effect::Todo(rest.to_owned())),
            "inbox" if self.plans_item() => self.effects.push(Effect::Inbox),
            _ => return false,
        }
        true
    }

    /// A chat beside an item of the todo tree leads on to the rest of that.
    pub fn plans_item(&self) -> bool {
        item_named(&self.opening.beside).is_some()
    }

    /// Whether this is the chat in which an intent is worked out.
    pub fn finds_out(&self) -> bool {
        self.opening.side == Side::Intent.name()
    }

    /// Starts the skill that makes an intent of what was said here. `words` go with it.
    pub fn write_intent(&mut self, words: &str) {
        self.send(Command::Run {
            name: Side::Intent.name().to_owned(),
            args: words.to_owned(),
        });
    }

    /// What a command is called here.
    pub(super) fn name_command(&self, b: &Builtin) -> &'static str {
        match b.name {
            "new" if self.is_beside() => "clear",
            n => n,
        }
    }

    /// What a command does here, or nothing where it has no use.
    pub(super) fn about_command(&self, b: &Builtin) -> Option<&'static str> {
        if !self.is_beside() {
            // Nothing tells of what is off until somebody turns it on.
            return (b.name != "move" || self.can_move()).then_some(b.about);
        }
        match b.name {
            "new" => Some("begin another chat; this one stays among the earlier ones"),
            "resume" => Some("go on with an earlier one of these chats"),
            "side" if self.is_side_chat() => Some("the earlier side chats"),
            "delete" => Some("delete this chat for good"),
            "model" => Some("pick or name a model for this chat"),
            "intent" if self.plans_item() => {
                Some("fill in the item from what the two of you found out")
            }
            "intent" if self.finds_out() => {
                Some("make a spec of what the two of you found out, or bring it up to date")
            }
            "todo" | "inbox" if self.plans_item() => Some(b.about),
            n if OF_A_SESSION.contains(&n) => None,
            _ => Some(b.about),
        }
    }

    /// It was deleted. The one before it takes its place, or an empty one.
    pub(super) fn chat_deleted(&mut self) {
        let next = self.earlier().next().map(|s| s.id.clone());
        self.others.clear();
        match next {
            Some(id) => self.open(&id),
            None => self.begin_anew(""),
        }
        self.later = Some("The chat is deleted.".to_owned());
    }
}

/// When it was used last. How it came from its session says nothing here.
fn ago(s: &SessionEntry) -> String {
    origin_of(&SessionEntry {
        ago: s.ago,
        ..SessionEntry::default()
    })
}
