//! Lists to pick from.

use cheaphand_protocol::{AgentMode, Permissions, Rule, Schedule};

use crate::Ask;

/// What picking a line does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// The slash command of this name.
    Command(String),
    /// A file for the `@word` that is being typed.
    File(String),
    /// An earlier message, to send again.
    Say(String),
    Model(String),
    Effort(String),
    /// Whether the model is for new sessions as well.
    Scope(bool),
    Session {
        id: String,
        cwd: String,
    },
    /// The sessions of every folder.
    AllSessions,
    Copy(String),
    Setting(String),
    Value {
        key: String,
        value: String,
    },
    /// The message to go back to before, and how it begins.
    Point {
        id: String,
        text: String,
    },
    Fork(String),
    /// The messages that a part of the conversation begins and ends before.
    Part {
        from: String,
        to: Option<String>,
    },
    Rewind {
        talk: bool,
        files: bool,
        mine: bool,
    },
    Mode(AgentMode),
    Permissions(Permissions),
    Rule(Rule),
    /// Takes the rule away.
    Forget(Rule),
    /// Carries out the plan with these modes.
    Go(AgentMode, Permissions),
    Server(String),
    ServerLogin(String),
    ServerSwitch(String, bool),
    ServerTools(String),
    Task(String),
    TaskOutput(String),
    Kill(String),
    Schedule(Schedule),
    Unschedule(u64),
    Unqueue(u64),
    /// What can be done with a plugin or a skill.
    Plugin(String),
    Skill(String),
    /// Opens the session again with the plugins and skills as they are.
    Reload,
    /// Asks the server for this.
    Act(Box<Ask>),
    /// Leaves things as they are.
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub hint: String,
    pub pick: Pick,
}

impl Item {
    pub fn new(label: impl Into<String>, hint: impl Into<String>, pick: Pick) -> Self {
        Self {
            label: label.into(),
            hint: hint.into(),
            pick,
        }
    }
}

/// A list in view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Menu {
    pub title: String,
    items: Vec<Item>,
    /// Which of `shown` is chosen.
    pub at: usize,
    /// Lines under the list on what its choices do.
    pub about: Vec<String>,
    /// It completes what is being typed, and goes away with it.
    pub typed: bool,
    /// Typing looks for lines with these letters. Otherwise it leaves the list.
    pub sought: Option<String>,
}

impl Menu {
    pub(crate) fn new(title: impl Into<String>, items: Vec<Item>) -> Self {
        Self {
            title: title.into(),
            items,
            ..Self::default()
        }
    }

    /// One that typing narrows down.
    pub(crate) fn searched(mut self) -> Self {
        self.sought = Some(String::new());
        self
    }

    pub(crate) fn completing(items: Vec<Item>, at: usize) -> Self {
        Self {
            typed: true,
            at: at.min(items.len().saturating_sub(1)),
            items,
            ..Self::default()
        }
    }

    pub(crate) fn about(mut self, about: Vec<String>) -> Self {
        self.about = about;
        self
    }

    /// Starts at the first line that fits.
    pub(crate) fn starting(mut self, fits: impl Fn(&Pick) -> bool) -> Self {
        self.at = self.items.iter().position(|i| fits(&i.pick)).unwrap_or(0);
        self
    }

    /// The lines that go with what was typed.
    pub fn shown(&self) -> Vec<&Item> {
        let want = self.sought.as_deref().unwrap_or_default().to_lowercase();
        self.items
            .iter()
            .filter(|i| {
                want.is_empty()
                    || i.label.to_lowercase().contains(&want)
                    || i.hint.to_lowercase().contains(&want)
            })
            .collect()
    }

    pub fn chosen(&self) -> Option<&Item> {
        self.shown().get(self.at).copied()
    }

    /// Moves the choice, around the ends.
    pub fn step(&mut self, back: bool) {
        let n = self.shown().len();
        if n == 0 {
            return;
        }
        self.at = if back {
            self.at.checked_sub(1).unwrap_or(n - 1)
        } else {
            (self.at + 1) % n
        };
    }

    /// Adds to what is looked for, or takes the last letter of it away. `false` where the list
    /// isn't one to look through, or there is no letter left.
    pub fn seek(&mut self, c: Option<char>) -> bool {
        let Some(s) = &mut self.sought else {
            return false;
        };
        match c {
            Some(c) => s.push(c),
            None if s.pop().is_none() => return false,
            None => {}
        }
        self.at = 0;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_narrowed_down() {
        let items = ["Fix the cart", "Write docs", "Fix login"]
            .map(|l| Item::new(l, "2 days ago", Pick::Nothing))
            .to_vec();
        let mut m = Menu::new("Sessions", items).searched();
        m.step(true);
        assert_eq!(m.chosen().unwrap().label, "Fix login");
        for c in "FIX".chars() {
            assert!(m.seek(Some(c)));
        }
        assert_eq!((m.shown().len(), m.at), (2, 0));
        m.step(false);
        m.step(false);
        assert_eq!(m.chosen().unwrap().label, "Fix the cart");
        m.seek(Some('!'));
        assert!(m.chosen().is_none());
        m.step(false);
        assert!(m.seek(None) && m.seek(None) && m.seek(None) && m.seek(None) && !m.seek(None));
        assert!(!Menu::new("", Vec::new()).seek(Some('x')));
    }
}
