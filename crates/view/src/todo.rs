//! The todo tree as a front end shows it: its lines with what they say, what is folded and chosen,
//! and what is asked of the server.

use std::collections::{BTreeMap, HashMap, HashSet};

use cheaphand_protocol::{
    Decision, Item, ItemChange, NewItem, Stage, StepState, Todo, Waiting, Why, WhyKind,
};
use cheaphand_text::first_line;
use serde_json::{Value, json};

mod picks;

pub use picks::Picks;

/// What is asked of the server about the tree and the inbox. Whatever it changes comes back with
/// the event `todo`, after which [`TodoAsk::Get`] has it all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TodoAsk {
    Get,
    /// The answer has the `id` of the new item.
    Add(NewItem),
    Change {
        id: u64,
        change: ItemChange,
    },
    /// Whether agents take what is next, and how many at once. The environment is what their
    /// sessions get.
    Run {
        on: bool,
        env: BTreeMap<String, String>,
    },
    AtOnce(u64),
    /// Only this one, whether the rest runs or not.
    Start {
        id: u64,
        env: BTreeMap<String, String>,
    },
    Stop {
        id: u64,
    },
    /// Answers a question of any session.
    Reply {
        session: String,
        question: String,
        text: String,
    },
    Allow {
        session: String,
        question: String,
        yes: bool,
    },
    /// The user is through with a review, which leaves the inbox until it is sent again.
    Dealt {
        session: String,
        review: u64,
    },
    /// The user has seen what a session came to.
    Seen {
        session: String,
    },
}

impl TodoAsk {
    /// The method and its parameters.
    pub fn request(&self) -> (&'static str, Value) {
        match self {
            Self::Get => ("todo.get", json!({})),
            Self::Add(n) => ("todo.add", json!(n)),
            Self::Change { id, change } => ("todo.change", json!({"id": id, "change": change})),
            Self::Run { on, env } => ("todo.run", json!({"on": on, "env": env})),
            Self::AtOnce(n) => ("todo.run", json!({"at_once": n})),
            Self::Start { id, env } => ("todo.start", json!({"id": id, "env": env})),
            Self::Stop { id } => ("todo.stop", json!({"id": id})),
            Self::Reply {
                session,
                question,
                text,
            } => (
                "session.reply",
                json!({"session": session, "id": question, "text": text}),
            ),
            Self::Allow {
                session,
                question,
                yes,
            } => {
                let decision = if *yes { Decision::Once } else { Decision::Deny };
                (
                    "session.answer",
                    json!({"session": session, "id": question, "decision": decision}),
                )
            }
            Self::Dealt { session, review } => (
                "about.change",
                json!({"session": session, "change": {"do": "dealt", "id": review}}),
            ),
            Self::Seen { session } => (
                "about.change",
                json!({"session": session, "change": {"do": "unread", "on": false}}),
            ),
        }
    }
}

/// The sign before an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mark {
    Draft,
    Ready,
    Working,
    NeedsYou,
    Done,
    Dropped,
}

impl Mark {
    pub fn of(i: &Item) -> Self {
        match i.stage {
            Stage::Open if i.draft => Self::Draft,
            Stage::Open => Self::Ready,
            Stage::Working => Self::Working,
            Stage::NeedsYou => Self::NeedsYou,
            Stage::Done => Self::Done,
            Stage::Dropped => Self::Dropped,
        }
    }

    pub const fn word(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Ready => "Ready",
            Self::Working => "Working",
            Self::NeedsYou => "Needs you",
            Self::Done => "Done",
            Self::Dropped => "Dropped",
        }
    }
}

/// A line of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: u64,
    pub deep: usize,
    pub title: String,
    pub mark: Mark,
    /// Whether what is under it shows, if there is anything.
    pub open: Option<bool>,
    /// It is what an agent takes next.
    pub next: bool,
    /// What else there is to say, or nothing.
    pub says: String,
}

/// What an item is called that has no title yet.
pub const UNNAMED: &str = "New item";

pub fn title_of(i: &Item) -> &str {
    if i.title.is_empty() {
        UNNAMED
    } else {
        &i.title
    }
}

/// What something waits for its user with, in one line.
pub fn why_line(w: &Why) -> String {
    let text = first_line(&w.text, 200);
    match w.kind {
        WhyKind::Question if !text.is_empty() => text,
        WhyKind::Question => "It has a question".to_owned(),
        WhyKind::Permission if !text.is_empty() => format!("May it run {text}"),
        WhyKind::Permission => "It asks for your permission".to_owned(),
        WhyKind::SaysDone => "Says it's done".to_owned(),
        WhyKind::AllDone => "All in it is done. Is it?".to_owned(),
        WhyKind::Stopped => "Stopped before it was done".to_owned(),
        WhyKind::Failed if text.is_empty() => "Something went wrong".to_owned(),
        WhyKind::Failed => text,
        WhyKind::Review => "Review".to_owned(),
    }
}

/// How far its agent is: the step it is at, of how many.
pub fn step_line(i: &Item) -> String {
    let all = i.steps.len();
    let at = { i.steps.iter() }
        .position(|s| s.state == StepState::Doing)
        .or_else(|| i.steps.iter().position(|s| s.state == StepState::Open));
    match at {
        Some(at) => format!(
            "Step {} of {all}: {}",
            at + 1,
            first_line(&i.steps[at].text, 80)
        ),
        None if all > 0 => format!("All {all} steps done"),
        None => String::new(),
    }
}

/// Where something that waits comes from: the items above it and itself, or a chat.
pub fn path_of(t: &Todo, w: &Waiting) -> Vec<String> {
    match t.item(w.item) {
        Some(i) => {
            let mut all: Vec<_> = t.above(i.id).into_iter().map(title_of).collect();
            all.reverse();
            all.push(title_of(i));
            all.into_iter().map(str::to_owned).collect()
        }
        None => vec!["Chat".to_owned(), w.chat.clone()],
    }
}

/// The tree with what its user folded and chose.
#[derive(Debug, Clone, Default)]
pub struct Tree {
    pub todo: Todo,
    /// The server told of it.
    pub known: bool,
    folded: HashSet<u64>,
    /// The chosen item, or 0.
    pub at: u64,
}

impl Tree {
    /// Whether there is anything to show. Until then nothing says that there is such a thing.
    pub fn is_used(&self) -> bool {
        !self.todo.items.is_empty()
    }

    /// Takes what the server gave.
    pub fn take(&mut self, todo: Todo) {
        self.todo = todo;
        self.known = true;
        let t = &self.todo;
        self.folded.retain(|f| t.item(*f).is_some());
        if self.at != 0 && t.item(self.at).is_none() {
            self.at = 0;
        }
    }

    pub fn is_folded(&self, id: u64) -> bool {
        self.folded.contains(&id)
    }

    pub fn fold(&mut self, id: u64, folded: bool) {
        if folded && self.todo.under(id).next().is_some() {
            self.folded.insert(id);
        } else {
            self.folded.remove(&id);
        }
    }

    /// Has the item in view, whatever was folded above it.
    pub fn choose(&mut self, id: u64) {
        for i in self.todo.above(id) {
            self.folded.remove(&i.id);
        }
        self.at = id;
    }

    /// The lines that show.
    pub fn rows(&self) -> Vec<Row> {
        let next = self.todo.next().map(|i| i.id);
        let all = self.todo.rows();
        // Looked up in one go, since there may be thousands.
        let above: HashSet<u64> = all.iter().map(|(i, _)| i.parent).collect();
        let mut done: HashMap<u64, (usize, usize)> = HashMap::new();
        for (i, _) in all.iter().rev() {
            let own = match i.stage {
                _ if above.contains(&i.id) => done.get(&i.id).copied().unwrap_or_default(),
                Stage::Dropped => (0, 0),
                stage => (usize::from(stage == Stage::Done), 1),
            };
            let sum = done.entry(i.parent).or_default();
            *sum = (sum.0 + own.0, sum.1 + own.1);
        }
        let mut held: HashMap<u64, &Item> = HashMap::new();
        for (i, _) in &all {
            let holds = i.draft || i.stage.is_over();
            if let Some(h) = held.get(&i.parent).copied().or(holds.then_some(*i)) {
                held.insert(i.id, h);
            }
        }
        let mut out = Vec::new();
        let mut hidden = usize::MAX;
        for (i, deep) in all {
            if deep > hidden {
                continue;
            }
            hidden = if self.is_folded(i.id) {
                deep
            } else {
                usize::MAX
            };
            let holds = above.contains(&i.id);
            let count = done.get(&i.id).filter(|_| holds).copied();
            out.push(Row {
                id: i.id,
                deep,
                title: title_of(i).to_owned(),
                mark: Mark::of(i),
                open: holds.then(|| !self.is_folded(i.id)),
                next: next == Some(i.id),
                says: self.says(i, count, held.get(&i.parent).copied()),
            });
        }
        out
    }

    /// What a line says beside its title: `count` are those in it that are done, and all of them, and
    /// `held` what keeps it from starting.
    fn says(&self, i: &Item, count: Option<(usize, usize)>, held: Option<&Item>) -> String {
        match i.stage {
            Stage::Working => step_line(i),
            Stage::NeedsYou => i.why.as_ref().map(why_line).unwrap_or_default(),
            Stage::Done | Stage::Dropped => String::new(),
            Stage::Open if let Some((done, all)) = count => format!("{done} of {all} done"),
            Stage::Open if i.draft => match self.todo.item(i.from) {
                Some(f) => format!("from {}", title_of(f)),
                None => String::new(),
            },
            Stage::Open => match held {
                Some(h) => format!("Waits for {}", title_of(h)),
                None => String::new(),
            },
        }
    }

    /// Chooses the line below, or the one above.
    pub fn step(&mut self, back: bool) {
        let rows = self.rows();
        let now = rows.iter().position(|r| r.id == self.at);
        let to = match now {
            None if back => rows.len().checked_sub(1),
            None => Some(0),
            Some(n) if back => n.checked_sub(1),
            Some(n) => Some(n + 1),
        };
        if let Some(r) = to.and_then(|t| rows.get(t)) {
            self.at = r.id;
        }
    }

    /// What the tree comes to: `1 working, 2 need you`.
    pub fn sum(&self) -> String {
        let need = self.todo.needing_you();
        let mut all = Vec::new();
        if self.todo.working() > 0 {
            all.push(format!("{} working", self.todo.working()));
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

#[cfg(test)]
mod tests {
    use cheaphand_protocol::Step;

    use super::*;

    fn tree() -> Tree {
        let mut t = Todo::default();
        for (title, parent, ready) in [
            ("shop", 0, true),
            ("pay", 1, true),
            ("coupons", 1, true),
            ("news", 0, false),
            ("footer", 4, true),
            ("", 0, false),
        ] {
            let n = NewItem {
                title: title.into(),
                outcome: "it works".into(),
                parent,
                ..NewItem::default()
            };
            let id = t.add(n, 1).unwrap();
            if ready {
                t.change(id, ItemChange::Ready { under: false }, 1).unwrap();
            }
        }
        let mut v = Tree::default();
        v.take(t);
        v
    }

    fn lines(t: &Tree) -> Vec<String> {
        let line = |r: Row| {
            let next = if r.next { " next" } else { "" };
            format!(
                "{}{}|{}|{}{next}",
                " ".repeat(r.deep),
                r.title,
                r.mark.word(),
                r.says
            )
        };
        t.rows().into_iter().map(line).collect()
    }

    #[test]
    fn each_line_says_how_it_is() {
        let mut t = tree();
        let i = t.todo.item_mut(2).unwrap();
        i.stage = Stage::Working;
        i.steps = vec![
            Step {
                text: "look".into(),
                state: StepState::Done,
            },
            Step {
                text: "write".into(),
                state: StepState::Doing,
            },
        ];
        t.todo.add_later(2, "refunds", "", 1).unwrap();
        assert_eq!(
            lines(&t),
            [
                "shop|Ready|0 of 3 done",
                " pay|Working|Step 2 of 2: write",
                " refunds|Draft|from pay",
                " coupons|Ready| next",
                "news|Draft|0 of 1 done",
                " footer|Ready|Waits for news",
                "New item|Draft|",
            ]
        );
        assert_eq!(t.sum(), "1 working");
    }

    #[test]
    fn it_folds_and_is_gone_through() {
        let mut t = tree();
        t.fold(1, true);
        t.fold(6, true);
        assert!(!t.is_folded(6), "there is nothing in it");
        assert_eq!(
            t.rows().iter().map(|r| r.id).collect::<Vec<_>>(),
            [1, 4, 5, 6]
        );
        t.step(false);
        t.step(false);
        assert_eq!(t.at, 4);
        t.step(true);
        t.step(true);
        assert_eq!(t.at, 1);
        t.choose(3);
        assert!(!t.is_folded(1));
        let mut now = t.todo.clone();
        now.change(1, ItemChange::Delete, 1).unwrap();
        t.take(now);
        assert_eq!(t.at, 0);
    }

    #[test]
    fn what_is_asked_goes_over_the_wire_by_its_names() {
        let change = ItemChange::Ready { under: true };
        let (method, params) = TodoAsk::Change { id: 3, change }.request();
        assert_eq!(method, "todo.change");
        assert_eq!(
            params,
            json!({"id": 3, "change": {"do": "ready", "under": true}})
        );
        let (method, params) = TodoAsk::AtOnce(2).request();
        assert_eq!((method, params), ("todo.run", json!({"at_once": 2})));
    }
}
