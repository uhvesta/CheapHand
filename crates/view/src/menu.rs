//! Lists to pick from.

use cheaphand_protocol::{AgentMode, Attachment, Permissions, Rule, Schedule, pull_of};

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
    /// Asks for the models again.
    Models,
    Session {
        id: String,
        cwd: String,
        /// The machine that it is on, if that is another one than this conversation's.
        host: String,
    },
    /// Something about the other machines.
    Machine(MachineWish),
    /// A session about this pull request.
    Pull(String),
    /// A change that the agent sent for review.
    Review(u64),
    /// The same of a session that may be another one.
    ReviewIn(String, Box<Attachment>),
    /// An earlier chat beside the same session.
    Chat(String),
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

/// The name of the machine that the window runs on, where others are named. It is none that `ssh`
/// takes.
pub const HERE: &str = "-";

/// What the user wants of another machine. Only the front end knows which there are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MachineWish {
    /// Shows them all, or with a name what can be done with that one. One that isn't known yet is
    /// added.
    Show(String),
    Add(String),
    Remove(String),
    /// Takes it off the list, to write its name anew.
    Rename(String),
    /// Begins a session there.
    Begin(String),
    /// Tries to reach it now.
    Reach(String),
    /// Puts there what it lacks.
    Mend(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub hint: String,
    pub pick: Pick,
    /// What can be set on the line itself, such as how hard a model thinks, and which of it is.
    pub levels: Vec<String>,
    pub level: usize,
    /// Something in it is unread.
    pub unread: bool,
}

impl Item {
    pub fn new(label: impl Into<String>, hint: impl Into<String>, pick: Pick) -> Self {
        Self {
            label: label.into(),
            hint: hint.into(),
            pick,
            levels: Vec::new(),
            level: 0,
            unread: false,
        }
    }

    pub fn level(&self) -> &str {
        self.levels.get(self.level).map_or("", String::as_str)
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
    /// A pull request can be named too, by its link.
    links: bool,
    linked: bool,
    /// Whether what is picked holds for all new sessions too, where that can be said, and what
    /// those have now.
    pub both: Option<bool>,
    /// What those are called.
    pub whom: &'static str,
    pub others: String,
}

impl Menu {
    pub fn new(title: impl Into<String>, items: Vec<Item>) -> Self {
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

    /// One in which the link of a pull request is a choice as well.
    pub(crate) fn with_links(mut self) -> Self {
        self.links = true;
        self
    }

    /// Looks for this from now on, where the list is one to look through.
    pub fn look_for(&mut self, text: String) {
        if self.sought.is_none() {
            return;
        }
        self.at = 0;
        if std::mem::take(&mut self.linked) {
            self.items.remove(0);
        }
        if self.links
            && let Some((repo, n)) = pull_of(text.trim())
        {
            let name = format!("{repo}#{n}");
            if !self
                .items
                .iter()
                .any(|i| i.pick == Pick::Pull(name.clone()))
            {
                let hint = format!("open {}", text.trim());
                self.items
                    .insert(0, Item::new(name.clone(), hint, Pick::Pull(name)));
                self.linked = true;
            }
        }
        self.sought = Some(text);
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

    /// One whose choice can be for all new sessions too.
    pub(crate) fn for_all(mut self, others: impl Into<String>) -> Self {
        self.both = Some(false);
        self.whom = "sessions";
        self.others = others.into();
        self
    }

    /// Not for all new sessions, but for all new side chats.
    pub(crate) fn of_side_chats(mut self) -> Self {
        self.whom = "side chats";
        self
    }

    /// Starts at the first line that fits.
    pub(crate) fn starting(mut self, fits: impl Fn(&Pick) -> bool) -> Self {
        self.at = self.items.iter().position(|i| fits(&i.pick)).unwrap_or(0);
        self
    }

    /// The lines that go with what was typed.
    pub fn shown(&self) -> Vec<&Item> {
        let want = self.sought.as_deref().unwrap_or_default();
        let want = want.trim().to_lowercase();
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

    pub(crate) fn has_model(&self) -> bool {
        self.items.iter().any(|i| matches!(i.pick, Pick::Model(_)))
    }

    /// Goes on where `old`, which had the same choices, was left.
    pub(crate) fn like(&mut self, old: &Self) {
        self.sought.clone_from(&old.sought);
        self.both = self.both.and(old.both);
        for i in &mut self.items {
            if let Some(o) = old
                .items
                .iter()
                .find(|o| o.pick == i.pick && o.levels == i.levels)
            {
                i.level = o.level;
            }
        }
        let at = old.chosen().map(|o| &o.pick);
        self.at = self
            .shown()
            .iter()
            .position(|i| Some(&i.pick) == at)
            .unwrap_or(0);
    }

    /// Whether a line has something to set on itself.
    pub fn has_levels(&self) -> bool {
        self.items.iter().any(|i| i.levels.len() > 1)
    }

    /// The next level of the chosen line, or the one before. `false` where it has none.
    pub fn turn(&mut self, back: bool) -> bool {
        let Some(i) = self.chosen().filter(|i| i.levels.len() > 1) else {
            return false;
        };
        let to = if back {
            i.level.saturating_sub(1)
        } else {
            (i.level + 1).min(i.levels.len() - 1)
        };
        self.set_level(self.at, to);
        true
    }

    /// Sets a level of a line in view, which is the chosen one from now on.
    pub fn set_level(&mut self, at: usize, level: usize) {
        self.at = at;
        let Some(pick) = self.chosen().map(|i| i.pick.clone()) else {
            return;
        };
        if let Some(i) = self.items.iter_mut().find(|i| i.pick == pick) {
            i.level = level.min(i.levels.len().saturating_sub(1));
        }
    }

    pub fn has_sessions(&self) -> bool {
        self.items
            .iter()
            .any(|i| matches!(i.pick, Pick::Session { .. }))
    }

    /// Marks the chosen session as unread, or as read. Answers which session, and what it is now.
    pub(crate) fn turn_unread(&mut self) -> Option<(String, bool)> {
        let pick = self.chosen()?.pick.clone();
        let Pick::Session { id, .. } = &pick else {
            return None;
        };
        let i = self.items.iter_mut().find(|i| i.pick == pick)?;
        i.unread = !i.unread;
        Some((id.clone(), i.unread))
    }

    /// Turns whether the choice is for all new sessions too. `false` where that can't be said.
    pub fn turn_both(&mut self) -> bool {
        let Some(b) = &mut self.both else {
            return false;
        };
        *b = !*b;
        true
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
        let Some(mut s) = self.sought.clone() else {
            return false;
        };
        match c {
            Some(c) => s.push(c),
            None if s.pop().is_none() => return false,
            None => {}
        }
        self.look_for(s);
        true
    }

    /// Takes away all that is looked for. `false` where the list isn't one to look through.
    pub fn clear(&mut self) -> bool {
        let seeks = self.sought.is_some();
        if seeks {
            self.look_for(String::new());
        }
        seeks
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
