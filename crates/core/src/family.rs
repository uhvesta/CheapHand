//! What an open session has to do with those above and below it. Each is an engine of its own; the
//! server stands between them.

use std::collections::HashMap;

use cheaphand_protocol::{AgentMode, Permissions, Rule};
use tokio::sync::watch;

use crate::core::Spent;

/// How many are at work in all the sessions that came from one, so that they share their places.
#[derive(Debug, Clone)]
pub struct Family(watch::Sender<HashMap<String, usize>>);

impl Default for Family {
    fn default() -> Self {
        Self(watch::channel(HashMap::new()).0)
    }
}

impl Family {
    /// Says how many are at work in one of the sessions.
    pub fn set(&self, session: &str, count: usize) {
        self.0.send_if_modified(|m| {
            let had = if count == 0 {
                m.remove(session)
            } else {
                m.insert(session.to_owned(), count)
            };
            had.unwrap_or(0) != count
        });
    }

    /// How many are at work in the others.
    pub(crate) fn others(&self, session: &str) -> usize {
        let m = self.0.borrow();
        m.iter()
            .filter(|(s, _)| *s != session)
            .map(|(_, n)| n)
            .sum()
    }

    pub(crate) fn news(&self) -> watch::Receiver<HashMap<String, usize>> {
        self.0.subscribe()
    }
}

/// What a session wants of those around it.
#[derive(Debug, Clone, PartialEq)]
pub enum Want {
    /// A message for a session below it, or one to be started for it.
    Child(Errand),
    /// What it asked for with this call isn't wanted any more.
    Stop { call: String },
    /// It used this much, or one below it did.
    Used(Spent),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Errand {
    pub call: String,
    /// The session, or empty for a new one.
    pub to: String,
    pub task: String,
    /// What a new one starts with.
    pub agent: String,
    pub model: String,
    pub effort: String,
    pub mode: AgentMode,
    pub permissions: Permissions,
    /// The rules that hold for the session that asks, and for no longer.
    pub rules: Vec<Rule>,
    /// How many levels of agents are above it.
    pub depth: u64,
}

/// What a session hears from those around it.
#[derive(Debug, Clone, PartialEq)]
pub enum Word {
    /// The session that a call is about.
    Took {
        call: String,
        session: String,
        title: String,
    },
    /// That one is done with what it was given.
    Done {
        call: String,
        text: String,
        status: String,
        ok: bool,
    },
    Used(Spent),
    /// A message from the session above.
    Told {
        session: String,
        title: String,
        text: String,
    },
}

const HEAD: (&str, &str) = ("[From the session \"", "\", which this one works for]\n");

/// A message from above, as the model reads it.
pub(crate) fn from_above(title: &str, text: &str) -> String {
    format!("{}{}{}{text}", HEAD.0, title.replace('"', "'"), HEAD.1)
}

/// The title and the text of such a message.
pub(crate) fn read_from_above(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix(HEAD.0)?.split_once(HEAD.1)
}

/// Whether a title was made from such a message.
pub(crate) fn is_from_above(title: &str) -> bool {
    title.starts_with(HEAD.0)
}

/// How much a session lets happen without a question.
const fn rank(p: Permissions) -> u8 {
    match p {
        Permissions::Never => 0,
        Permissions::Ask => 1,
        Permissions::Edits => 2,
        Permissions::Auto => 3,
        Permissions::All => 4,
    }
}

/// Whether `a` lets more happen than `b`.
pub fn looser(a: Permissions, b: Permissions) -> bool {
    rank(a) > rank(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_from_above_is_known_again() {
        let text = from_above("Fix \"it\"", "do\nthis");
        assert_eq!(read_from_above(&text), Some(("Fix 'it'", "do\nthis")));
        assert_eq!(read_from_above("do this"), None);
    }

    #[test]
    fn places_are_counted_over_all() {
        let f = Family::default();
        f.set("a", 2);
        f.set("b", 1);
        assert_eq!((f.others("a"), f.others("c")), (1, 3));
        f.set("a", 0);
        assert_eq!(f.others("c"), 1);
    }
}
