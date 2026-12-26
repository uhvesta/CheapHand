//! Lists to pick from.

use std::cmp::Reverse;
use std::collections::HashMap;

use cheaphand_protocol::{AgentMode, Attachment, Permissions, Rule, Schedule, pull_of};

use crate::{Ask, CarryPick, KindPick, Which, has_words};

/// What picking a line does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// The slash command of this name.
    Command(String),
    /// The slash command with these words behind it.
    Line(String),
    /// A file for the `@word` that is being typed.
    File(String),
    /// A skill for the `/word` that is being typed within a message.
    Skilled(String),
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
    /// Something about moving a session to one of them.
    Carry(CarryPick),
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
    /// A session that can't be opened, and why.
    Cant(String),
    Copy(String),
    Setting(String),
    /// Writes this setting, though it has values to pick from.
    Write(String),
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
    /// The rules, which come before that.
    Rules,
    Rule(Rule),
    /// Takes the rule away.
    Forget(Rule),
    /// Carries out the plan with these modes.
    Go(AgentMode, Permissions),
    Server(String),
    ServerLogin(String),
    ServerSwitch(String, bool),
    ServerTools(String),
    /// Opens the conversation of the sub-agent that this call started.
    Agent(String),
    /// Goes to a tool call that is at work.
    Running(String),
    /// Shows what a command in the background wrote.
    Task {
        id: String,
        call: String,
    },
    Schedule(Schedule),
    Unschedule(u64),
    /// Takes back what waits.
    Unqueue(Which),
    /// What can be done with a plugin or a skill.
    Plugin(String),
    Skill(String),
    /// Opens the session again with the plugins and skills as they are.
    Reload,
    /// Something about the kinds of chats.
    Kind(KindPick),
    /// Asks the server for this.
    Act(Box<Ask>),
    /// Leaves things as they are.
    Nothing,
}

/// The keys of a front end under their headings, each with what it does.
pub type Keys = &'static [(&'static str, &'static [(&'static str, &'static str)])];

/// Lines that tell of these keys.
pub fn key_items(keys: Keys, named: impl Fn(&str) -> String) -> Vec<Item> {
    let mut out = Vec::new();
    for (group, keys) in keys {
        for (key, what) in *keys {
            let what = named(what);
            out.push(Item {
                group,
                plain: true,
                // The line itself has room for a short one.
                about: if what.len() > 75 {
                    what.clone()
                } else {
                    String::new()
                },
                ..Item::new(named(key), what, Pick::Nothing)
            });
        }
    }
    out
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

/// A line of a table of sessions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    /// When it was used and begun, in milliseconds of Unix time, and in words.
    pub used: u64,
    pub created: u64,
    pub used_said: String,
    pub created_said: String,
    /// The program or the machine that has it, or empty for cheaphand here.
    pub from: String,
    /// Its folder.
    pub place: String,
    /// 2 for one of the folder that is asked from, 1 for its repository.
    pub near: u8,
    /// All that it is found by, in small letters.
    pub(crate) finds: String,
}

/// What a table is ordered by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    /// This folder first, then its repository, and in each the last used.
    #[default]
    Relevance,
    Used,
    Created,
}

impl Sort {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Relevance => "relevance",
            Self::Used => "last updated",
            Self::Created => "created",
        }
    }
}

/// What a list of sessions has beside its lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionTable {
    /// Where sessions can be from, the first being all.
    pub sources: Vec<String>,
    pub source: usize,
    pub sort: Sort,
    /// What was looked for in the conversations, and where that is, by the id of a session.
    pub(crate) looked: String,
    pub(crate) said: HashMap<String, String>,
    pub(crate) looks: bool,
}

/// Whether a word is the beginning of this id. A shorter one can be a word like any other.
pub fn is_id(word: &str, id: &str) -> bool {
    word.len() >= 4 && id.starts_with(word)
}

/// The source with the sessions of the folder that is asked from.
pub(crate) const THIS_FOLDER: &str = "This folder";
pub const OURS: &str = "cheaphand";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub hint: String,
    pub pick: Pick,
    /// What can be set on the line itself, such as how hard a model thinks, and which of it is.
    pub levels: Vec<String>,
    pub level: usize,
    /// A second thing that can be set on it, which is how much context a model is given.
    pub sizes: Vec<String>,
    pub size: usize,
    /// The heading it stands under.
    pub group: &'static str,
    /// Another word that finds it, such as what a setting is called in the file.
    pub also: String,
    /// What it does, in a sentence that shows while it is chosen.
    pub about: String,
    /// It is as it is by itself, so that what was changed stands out.
    pub plain: bool,
    /// Something in it is unread.
    pub unread: bool,
    /// What a table shows of it.
    pub row: Option<Box<Row>>,
}

impl Item {
    pub fn new(label: impl Into<String>, hint: impl Into<String>, pick: Pick) -> Self {
        Self {
            label: label.into(),
            hint: hint.into(),
            pick,
            levels: Vec::new(),
            level: 0,
            sizes: Vec::new(),
            size: 0,
            group: "",
            also: String::new(),
            about: String::new(),
            plain: false,
            unread: false,
            row: None,
        }
    }

    pub(crate) fn in_table(mut self, mut row: Row) -> Self {
        row.finds = format!("{}\n{}\n{}", self.label, row.place, row.from).to_lowercase();
        self.row = Some(Box::new(row));
        self
    }

    pub fn level(&self) -> &str {
        self.levels.get(self.level).map_or("", String::as_str)
    }

    pub fn size(&self) -> &str {
        self.sizes.get(self.size).map_or("", String::as_str)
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
    /// What is typed is the new value of this setting, and there is nothing to pick.
    pub writes: String,
    /// Another list led to it, and Escape goes back there.
    pub back: bool,
    /// It was seen where it came from.
    pub(crate) minded: bool,
    /// It lists what is at work, and changes with that. `x` stops the chosen one.
    pub works: bool,
    /// What the user stopped in it.
    pub(crate) halted: Vec<Pick>,
    /// What was asked for can only be the chosen line, which is to be taken right away.
    pub sure: bool,
    /// It is a table of sessions.
    pub table: Option<SessionTable>,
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

    /// One of sessions, with where they are from.
    pub(crate) fn tabled(mut self, sources: Vec<String>) -> Self {
        self.table = Some(SessionTable {
            sources,
            ..SessionTable::default()
        });
        self
    }

    /// The lines of a table that go with its source and with what was typed. Those with the words
    /// in their name or folder come before those in which they were only said.
    fn in_table<'a>(&'a self, t: &SessionTable, want: &str) -> Vec<&'a Item> {
        let source = t.sources.get(t.source).map(String::as_str);
        let of = |r: &Row| match source {
            _ if t.source == 0 => true,
            Some(THIS_FOLDER) => r.near == 2,
            Some(OURS) => r.from.is_empty(),
            Some(s) => r.from == s,
            None => true,
        };
        let words: Vec<_> = want.split_whitespace().collect();
        let mut out: Vec<_> = { self.items.iter() }
            .filter_map(|i| {
                let r = i.row.as_deref().filter(|r| of(r))?;
                let named = { words.iter() }.all(|w| r.finds.contains(w) || is_id(w, &r.id));
                let said =
                    || matches!(&i.pick, Pick::Session { id, .. } if t.said.contains_key(id));
                let near = if t.sort == Sort::Relevance { r.near } else { 0 };
                let time = if t.sort == Sort::Created {
                    r.created
                } else {
                    r.used
                };
                (named || said()).then_some(((!named, Reverse((near, time))), i))
            })
            .collect();
        out.sort_by_key(|(k, _)| *k);
        out.into_iter().map(|(_, i)| i).collect()
    }

    /// The next source, or the one before. `false` where there is none to change.
    pub fn turn_source(&mut self, back: bool) -> bool {
        let Some(t) = &mut self.table else {
            return false;
        };
        let n = t.sources.len();
        t.source = (t.source + if back { n - 1 } else { 1 }) % n;
        self.at = 0;
        true
    }

    pub fn set_source(&mut self, at: usize) {
        if let Some(t) = &mut self.table {
            t.source = at.min(t.sources.len() - 1);
            self.at = 0;
        }
    }

    /// Orders a table by the next thing. `false` in any other list.
    pub fn turn_sort(&mut self) -> bool {
        let Some(t) = &mut self.table else {
            return false;
        };
        t.sort = match t.sort {
            Sort::Relevance => Sort::Used,
            Sort::Used => Sort::Created,
            Sort::Created => Sort::Relevance,
        };
        self.at = 0;
        true
    }

    /// What is to be looked for in the conversations now, if that wasn't done and isn't under way.
    pub(crate) fn look_up(&mut self) -> Option<String> {
        /// Shorter words are in every one of them.
        const LEAST: usize = 3;
        let want = self.sought.as_deref()?.trim();
        let t = self.table.as_mut().filter(|t| !t.looks)?;
        if t.looked == want {
            return None;
        }
        want.clone_into(&mut t.looked);
        t.said.clear();
        if want.chars().count() < LEAST {
            return None;
        }
        t.looks = true;
        Some(want.to_owned())
    }

    /// Those sessions are where it was said. The line that is chosen stays so.
    pub(crate) fn said_in(&mut self, text: &str, all: HashMap<String, String>) {
        let at = self.chosen().map(|i| i.pick.clone());
        let Some(t) = &mut self.table else { return };
        t.looks = false;
        if t.looked != text {
            return;
        }
        t.said = all;
        if let Some(at) = at
            && let Some(i) = self.shown().iter().position(|i| i.pick == at)
        {
            self.at = i;
        }
    }

    /// The id of the session that is chosen in a table.
    pub fn session_id(&self) -> Option<&str> {
        self.table.as_ref()?;
        self.chosen()?.row.as_deref().map(|r| r.id.as_str())
    }

    /// Where in the chosen session it was said what is looked for.
    pub fn said(&self) -> Option<&str> {
        let t = self.table.as_ref().filter(|t| !t.said.is_empty())?;
        let Pick::Session { id, .. } = &self.chosen()?.pick else {
            return None;
        };
        t.said.get(id).map(String::as_str)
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

    /// One in which a setting is written.
    pub(crate) fn writing(title: impl Into<String>, key: &str, value: &str) -> Self {
        Self {
            title: title.into(),
            writes: key.to_owned(),
            sought: Some(value.to_owned()),
            ..Self::default()
        }
    }

    /// Starts at the first line that fits.
    pub(crate) fn starting(mut self, fits: impl Fn(&Pick) -> bool) -> Self {
        self.at = self.items.iter().position(|i| fits(&i.pick)).unwrap_or(0);
        self
    }

    pub(crate) fn items(&self) -> &[Item] {
        &self.items
    }

    /// Has these lines from now on, and stays at the one that is chosen.
    pub(crate) fn renew(&mut self, items: Vec<Item>) {
        let at = self.chosen().map(|i| i.pick.clone());
        self.items = items;
        let at = at.and_then(|p| self.items.iter().position(|i| i.pick == p));
        self.at = at.unwrap_or(0);
    }

    /// The lines that go with what was typed.
    pub fn shown(&self) -> Vec<&Item> {
        let want = self.sought.as_deref().unwrap_or_default();
        if let Some(t) = &self.table {
            return self.in_table(t, &want.trim().to_lowercase());
        }
        let fits = |i: &&Item| has_words(want, &[&i.label, &i.hint, &i.also, i.group]);
        self.items.iter().filter(fits).collect()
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
        for i in &mut self.items {
            if let Some(o) = old.items.iter().find(|o| o.pick == i.pick) {
                if o.levels == i.levels {
                    i.level = o.level;
                }
                if o.sizes == i.sizes {
                    i.size = o.size;
                }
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
    pub fn any_levels(&self) -> bool {
        let sets = |i: &Item| i.levels.len() > 1 || i.sizes.len() > 1;
        self.items.iter().any(sets)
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
        self.table.is_some()
            || self
                .items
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

    /// The next size of the chosen line, and after the last the first. `false` where it has none.
    pub fn turn_size(&mut self) -> bool {
        let Some(i) = self.chosen().filter(|i| i.sizes.len() > 1) else {
            return false;
        };
        let (pick, to) = (i.pick.clone(), (i.size + 1) % i.sizes.len());
        if let Some(i) = self.items.iter_mut().find(|i| i.pick == pick) {
            i.size = to;
        }
        true
    }

    /// Sets the size of a line in view, which is the chosen one from now on.
    pub fn set_size(&mut self, at: usize, size: usize) {
        self.at = at;
        let Some(i) = self.chosen().filter(|i| size < i.sizes.len()) else {
            return;
        };
        let pick = i.pick.clone();
        if let Some(i) = self.items.iter_mut().find(|i| i.pick == pick) {
            i.size = size;
        }
    }

    /// The keys that do something in it, each with what that is, in the order in which they are
    /// told.
    pub fn keys(&self) -> Vec<(&'static str, &'static str)> {
        if !self.writes.is_empty() {
            return vec![("Enter", "saves it"), self.escapes()];
        }
        let mut out = Vec::new();
        if self.any_levels() {
            out.push(("\u{2191} \u{2193}", "model"));
        }
        // Only what the chosen one has.
        if let Some(i) = self.chosen() {
            if i.levels.len() > 1 {
                out.push(("\u{2190} \u{2192}", "effort"));
            }
            if i.sizes.len() > 1 {
                out.push(("Tab", "context"));
            }
        }
        let setting = |i: &Item| matches!(i.pick, Pick::Setting(_));
        let does = if self.has_sessions() {
            "opens it"
        } else if self.works {
            match self.chosen().map(|i| &i.pick) {
                Some(Pick::Agent(_)) => "opens it, to see and talk to",
                Some(Pick::Task { .. }) => "shows its output",
                Some(Pick::Running(_)) => "goes to it",
                _ => "opens it",
            }
        } else if self.items.first().is_some_and(setting) {
            "changes it"
        } else {
            "picks"
        };
        // With nothing in it there is nothing to pick.
        let some = !self.shown().is_empty();
        if let Some(t) = &self.table {
            out.extend(some.then_some(("Enter", does)));
            out.push(("\u{2190} \u{2192}", "source"));
            out.push((
                "Tab",
                match t.sort {
                    Sort::Relevance => "sort: relevance",
                    Sort::Used => "sort: last updated",
                    Sort::Created => "sort: created",
                },
            ));
            out.push(("Ctrl-T", "unread or read"));
            out.push(self.escapes());
            return out;
        }
        out.extend(some.then_some(("Enter", does)));
        if self.works && self.chosen().is_some_and(|i| !i.plain) {
            out.push(("x", "stops it"));
        }
        if self.has_sessions() {
            out.push(("Ctrl-T", "unread or read"));
        }
        out.push(self.escapes());
        out
    }

    /// What stands there while no line does.
    pub fn says_empty(&self) -> &'static str {
        if self.items.is_empty() {
            "There are none yet."
        } else {
            "Nothing fits."
        }
    }

    const fn escapes(&self) -> (&'static str, &'static str) {
        ("Esc", if self.back { "back" } else { "closes" })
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

    /// Goes on by some lines at once, no farther than the first or the last.
    pub fn leap(&mut self, by: usize, back: bool) {
        let last = self.shown().len().saturating_sub(1);
        self.at = if back {
            self.at.saturating_sub(by)
        } else {
            self.at.saturating_add(by).min(last)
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
        m.sought = Some("ago cart ".into());
        assert_eq!(m.shown().len(), 1);
        m.sought = Some("fix".into());
        m.step(false);
        m.step(false);
        assert_eq!(m.chosen().unwrap().label, "Fix the cart");
        m.seek(Some('!'));
        assert!(m.chosen().is_none());
        m.step(false);
        assert!(m.seek(None) && m.seek(None) && m.seek(None) && m.seek(None) && !m.seek(None));
        assert!(!Menu::new("", Vec::new()).seek(Some('x')));
    }

    #[test]
    fn a_size_is_set_though_two_lines_do_the_same() {
        let one = Item {
            sizes: vec!["200k".into(), "1m".into()],
            ..Item::new("m", "", Pick::Model("m".into()))
        };
        let other = Item {
            sizes: vec!["200k".into()],
            ..Item::new("n", "", Pick::Model("n".into()))
        };
        let mut m = Menu::new("Models", vec![one.clone(), one, other]);
        m.set_size(1, 1);
        assert_eq!((m.at, m.items()[0].size()), (1, "1m"));
        m.set_size(0, 0);
        assert_eq!(m.chosen().unwrap().size(), "200k");
        m.set_size(2, 1);
        assert_eq!((m.at, m.chosen().unwrap().size()), (2, "200k"));
    }
}
