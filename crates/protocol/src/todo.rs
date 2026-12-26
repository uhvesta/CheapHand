//! The todo tree: work that a person writes down and that agents do, one item at a time. It is an
//! optional way of working, and nobody hears of it who has no item. The server keeps it. What may be
//! done to it, and by whom, is all in [`rules`].

mod proposal;
mod rules;

pub use proposal::{FORMAT, items_in};
pub use rules::{Act, Actor, DRAFTS_HOLD_BACK, FOLLOW_UPS_ARE, Refused, allowed, next_state};

use serde::{Deserialize, Serialize};

use crate::Attachment;

/// How far an item is thought out. Only a person says so.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// Its scope is still open. Agents add nothing to it, and what is ready in it can be worked on.
    /// It only stands at the top, or in another one like it.
    Incomplete,
    /// It is written down, and no agent may begin it yet.
    Draft,
    #[default]
    Ready,
}

impl Mark {
    pub const ALL: [Self; 3] = [Self::Ready, Self::Draft, Self::Incomplete];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Incomplete => "Incomplete spec",
            Self::Draft => "Draft",
            Self::Ready => "Ready",
        }
    }

    pub const fn about(self) -> &'static str {
        match self {
            Self::Incomplete => "you're still working it out: agents add nothing to it",
            Self::Draft => "no agent begins it",
            Self::Ready => "an agent can take it",
        }
    }
}

/// Where the work on an item stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Progress {
    #[default]
    Open,
    Working,
    /// Something in it waits for the person, which [`TodoItem::ask`] says.
    NeedsYou,
    /// It waits for another item, or for something outside.
    Blocked,
    /// The person agreed that it is done.
    Done,
    Dropped,
}

impl Progress {
    pub const ALL: [Self; 6] = [
        Self::Open,
        Self::Working,
        Self::NeedsYou,
        Self::Blocked,
        Self::Done,
        Self::Dropped,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Working => "Working",
            Self::NeedsYou => "Needs you",
            Self::Blocked => "Blocked",
            Self::Done => "Done",
            Self::Dropped => "Dropped",
        }
    }

    /// Nothing more is to be done.
    pub const fn over(self) -> bool {
        matches!(self, Self::Done | Self::Dropped)
    }
}

/// A step of the agent's, inside the item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodoStep {
    pub text: String,
    pub done: bool,
}

/// What an item wants of the person.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskKind {
    /// The agent asks something. `todo.say` answers it.
    #[default]
    Question,
    /// It wants to run something that has to be asked about. The session's `session.answer` takes
    /// the answer to `id`.
    Permission,
    /// The agent says that it is done.
    Done,
    /// It ended without that: it stopped by itself, was stopped, or failed.
    Stopped,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodoAsk {
    pub kind: AskKind,
    /// The question's or the permission's, for the session's own commands.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

/// Something that an agent thought of for later, where it can't stand as an item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Suggestion {
    pub id: u64,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub done_when: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodoItem {
    pub id: u64,
    /// The item it is in, or 0.
    #[serde(skip_serializing_if = "none")]
    pub parent: u64,
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub done_when: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub mark: Mark,
    pub progress: Progress,
    /// Why it is blocked, in a few words; or what came of one that is done.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// The item that it waits for, or 0.
    #[serde(skip_serializing_if = "none")]
    pub waits: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<TodoAsk>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<TodoStep>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Attachment>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<Suggestion>,
    /// The item whose agent thought of it, or 0.
    #[serde(skip_serializing_if = "none")]
    pub from: u64,
    /// Its chat, once it was opened or worked on: a session as any other.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session: String,
    /// That chat is in the list of sessions too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shown: bool,
    /// Where its agent works, once it does.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// When it was written down and last changed, in milliseconds of Unix time.
    pub created: u64,
    pub changed: u64,
    /// Its agent has been told what it is about.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub told: bool,
}

/// All of it, as `todo.read` and every change give it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodoTree {
    /// Another one each time that something changed.
    pub rev: u64,
    /// Items that can be worked on are begun as long as this is on.
    pub running: bool,
    /// It was paused, and what is at work stops after the step it is at.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pausing: bool,
    /// Why it isn't running any more, if nobody paused it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// How many are worked on at once.
    pub at_once: u64,
    /// The one that is begun next, or 0.
    #[serde(skip_serializing_if = "none")]
    pub next: u64,
    /// The person's order, from top to bottom: each before those in it, which come right after it.
    pub items: Vec<TodoItem>,
}

/// An item to add, with those in it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TodoNew {
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub done_when: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub mark: Mark,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Self>,
}

/// What a person does to the tree, which is what `todo.change` takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum TodoChange {
    /// Into the item `parent`, or at the top with 0; before the item `before`, or at the end with 0.
    /// `session` is the chat that proposed them, whose proposal is dealt with then.
    Add {
        #[serde(default)]
        parent: u64,
        #[serde(default)]
        before: u64,
        items: Vec<TodoNew>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        session: String,
    },
    /// Makes an item of a session, which is its chat from then on. Its pinned intent gives the words.
    Adopt {
        session: String,
        #[serde(default)]
        parent: u64,
        #[serde(default)]
        mark: Option<Mark>,
    },
    /// What isn't there stays.
    Edit {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        done_when: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    /// With `within`, all that is in it too, as far as it can be marked so.
    Mark {
        id: u64,
        mark: Mark,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        within: bool,
    },
    Move {
        id: u64,
        #[serde(default)]
        parent: u64,
        #[serde(default)]
        before: u64,
    },
    Attach {
        id: u64,
        target: String,
    },
    Detach {
        id: u64,
        link: u64,
    },
    /// It waits for the item `on`, or for what `why` says.
    Block {
        id: u64,
        #[serde(default)]
        on: u64,
        #[serde(default)]
        why: String,
    },
    Unblock {
        id: u64,
    },
    /// It is done. The person agrees.
    Agree {
        id: u64,
    },
    /// It isn't to be done.
    Drop {
        id: u64,
    },
    /// It is to be done after all, or again.
    Reopen {
        id: u64,
    },
    /// Takes it out of the tree, with all that is in it. Chats stay, as sessions in the list.
    Remove {
        id: u64,
    },
    /// Makes an item of a suggestion, which stands after the one it is on, or lets go of it.
    Accept {
        id: u64,
        suggestion: u64,
        #[serde(default)]
        mark: Option<Mark>,
    },
    Dismiss {
        id: u64,
        suggestion: u64,
    },
    /// Its chat is in the list of sessions too, or no more.
    Show {
        id: u64,
        on: bool,
    },
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
fn none(n: &u64) -> bool {
    *n == 0
}

impl TodoTree {
    pub fn get(&self, id: u64) -> Option<&TodoItem> {
        self.items.iter().find(|i| i.id == id)
    }

    /// Where it stands in [`Self::items`], and where what is in it ends.
    pub fn span(&self, id: u64) -> Option<std::ops::Range<usize>> {
        let at = self.items.iter().position(|i| i.id == id)?;
        let mut within = vec![id];
        let mut end = at + 1;
        while let Some(i) = self.items.get(end).filter(|i| within.contains(&i.parent)) {
            within.push(i.id);
            end += 1;
        }
        Some(at..end)
    }

    /// Those right in it, or at the top with 0.
    pub fn children(&self, id: u64) -> impl Iterator<Item = &TodoItem> {
        self.items.iter().filter(move |i| i.parent == id)
    }

    /// The items over it, the nearest first.
    pub fn above(&self, id: u64) -> impl Iterator<Item = &TodoItem> {
        let mut at = self.get(id).map_or(0, |i| i.parent);
        // A file that somebody wrote by hand may go in circles.
        let mut left = self.items.len();
        std::iter::from_fn(move || {
            let i = self.get(at).filter(|_| left > 0)?;
            left -= 1;
            at = i.parent;
            Some(i)
        })
    }

    pub fn depth(&self, id: u64) -> usize {
        self.above(id).count()
    }

    /// How many of those in it that nothing is in are done, and how many there are, without the ones
    /// that were dropped.
    pub fn count(&self, id: u64) -> (usize, usize) {
        let Some(span) = self.span(id) else {
            return (0, 0);
        };
        let leaf = |i: &&TodoItem| self.children(i.id).next().is_none();
        let all: Vec<_> = self.items[span.start + 1..span.end]
            .iter()
            .filter(leaf)
            .filter(|i| i.progress != Progress::Dropped)
            .collect();
        let done = all.iter().filter(|i| i.progress == Progress::Done).count();
        (done, all.len())
    }

    /// Those that want something of the person.
    pub fn need_you(&self) -> impl Iterator<Item = &TodoItem> {
        self.items
            .iter()
            .filter(|i| i.progress == Progress::NeedsYou)
    }

    pub fn working(&self) -> usize {
        let at_work = |i: &&TodoItem| i.progress == Progress::Working;
        self.items.iter().filter(at_work).count()
    }

    /// `1 working, 2 need you`, or nothing.
    pub fn line(&self) -> String {
        let need = self.need_you().count();
        let mut all = Vec::new();
        if self.working() > 0 {
            all.push(format!("{} working", self.working()));
        }
        if need > 0 {
            all.push(format!(
                "{need} need{} you",
                if need == 1 { "s" } else { "" }
            ));
        }
        all.join(", ")
    }
}
