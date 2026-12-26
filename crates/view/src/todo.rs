//! The todo tree as a front end shows it: which lines there are, what each says, what the one that
//! is chosen wants of the person, and what is to be asked of the server.

use std::collections::{BTreeMap, HashSet};

use cheaphand_protocol::{
    AskKind, Command, Decision, FOLLOW_UPS_ARE, Keep, Mark, Progress, TodoChange, TodoItem,
    TodoNew, TodoTree,
};
use cheaphand_text::{first_line, plural};
use serde_json::{Value, json};

use crate::Ask;

/// What somebody wants of the list from within a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TodoWish {
    Show,
    /// A new item at the end.
    Add(String),
    /// Makes an item of this session.
    This(String),
    /// Has the agent of this session propose items.
    Propose(String),
}

/// How what an item says about itself is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Quiet,
    /// It is being worked on.
    Busy,
    /// It waits for the person.
    Asks,
    Good,
    /// It isn't thought out yet.
    Open,
}

/// What the person can do about what an item wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Say(String),
    /// They write it themselves.
    Write,
    Allow,
    Deny,
    Agree,
    /// A suggestion, by its number.
    Accept(u64),
    Dismiss(u64),
}

/// What the chosen item wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wants {
    pub head: String,
    pub text: String,
    pub replies: Vec<(String, Reply)>,
}

#[derive(Debug, Default)]
pub struct Todos {
    pub tree: TodoTree,
    /// The server was asked for it, and it came.
    pub known: bool,
    /// The item that is chosen.
    pub at: u64,
    folded: HashSet<u64>,
    /// Why something couldn't be done, until the next thing is.
    pub wrong: String,
    /// What is to be asked of the server.
    pub asks: Vec<Ask>,
    /// The environment that agents get.
    pub env: BTreeMap<String, String>,
}

/// How an item is marked in front of its title.
pub fn sign_of(i: &TodoItem) -> char {
    match (i.progress, i.mark) {
        (Progress::Done, _) => '✓',
        (Progress::Working, _) => '●',
        (Progress::NeedsYou, _) => '?',
        (Progress::Blocked, _) => '–',
        (Progress::Dropped, _) => '×',
        (Progress::Open, Mark::Ready) => '○',
        (Progress::Open, _) => '◌',
    }
}

/// What it is waiting for, as one says it.
fn waits_for(t: &TodoTree, i: &TodoItem) -> String {
    match t.get(i.waits) {
        Some(w) if i.why.is_empty() => format!("waits for \"{}\"", w.title),
        _ if i.why.is_empty() => "blocked".to_owned(),
        _ => first_line(&i.why, 60),
    }
}

/// How an item stands, in a few words.
pub fn facts_of(t: &TodoTree, i: &TodoItem) -> (String, Tone) {
    let (done, all) = t.count(i.id);
    let parent = t.children(i.id).next().is_some();
    let steps = i.steps.iter().filter(|s| s.done).count();
    let mut words = Vec::new();
    let tone = match i.progress {
        Progress::Done => {
            words.push("done".to_owned());
            Tone::Good
        }
        Progress::Dropped => {
            words.push("dropped".to_owned());
            Tone::Quiet
        }
        Progress::NeedsYou => {
            let done = i.ask.as_ref().is_some_and(|a| a.kind == AskKind::Done);
            words.push(if done { "done? you say" } else { "needs you" }.to_owned());
            Tone::Asks
        }
        Progress::Working if i.steps.is_empty() => {
            words.push("working".to_owned());
            Tone::Busy
        }
        Progress::Working => {
            let at = (steps + 1).min(i.steps.len());
            words.push(format!("working, step {at} of {}", i.steps.len()));
            Tone::Busy
        }
        Progress::Blocked => {
            words.push(waits_for(t, i));
            Tone::Quiet
        }
        Progress::Open if i.mark != Mark::Ready => {
            words.push(i.mark.label().to_lowercase());
            Tone::Open
        }
        Progress::Open if parent => Tone::Quiet,
        Progress::Open if t.next == i.id => {
            words.push("next".to_owned());
            Tone::Quiet
        }
        Progress::Open => {
            words.push(t.held_back(i.id).unwrap_or("ready").to_owned());
            Tone::Quiet
        }
    };
    if parent && all > 0 && i.progress != Progress::Done {
        words.push(format!("{done} of {all} done"));
    }
    if !i.suggestions.is_empty() {
        words.push(plural(i.suggestions.len(), "suggestion"));
    }
    (words.join(", "), tone)
}

impl Todos {
    /// The items in view, those in a folded one left out.
    pub fn rows(&self) -> Vec<&TodoItem> {
        let shows = |i: &&TodoItem| !self.tree.above(i.id).any(|a| self.folded.contains(&a.id));
        self.tree.items.iter().filter(shows).collect()
    }

    pub fn chosen(&self) -> Option<&TodoItem> {
        self.tree.get(self.at)
    }

    pub fn is_folded(&self, id: u64) -> bool {
        self.folded.contains(&id)
    }

    pub fn has_children(&self, id: u64) -> bool {
        self.tree.children(id).next().is_some()
    }

    pub fn read(&mut self) {
        self.ask("read", json!({}));
    }

    fn ask(&mut self, name: &'static str, params: Value) {
        self.wrong.clear();
        self.asks.push(Ask::Todo { name, params });
    }

    /// What the server says to that.
    pub fn answered(&mut self, answer: Result<Value, String>) {
        match answer.map(serde_json::from_value::<TodoTree>) {
            Ok(Ok(t)) if t.rev >= self.tree.rev || !self.known => self.take(t),
            // It says something else than how the tree is, or that is old.
            Ok(_) => {}
            Err(why) => self.wrong = why,
        }
    }

    fn take(&mut self, t: TodoTree) {
        let first = !self.known;
        let was = std::mem::replace(&mut self.tree, t);
        self.known = true;
        // The one that was added last is what the person looks at.
        let new = { self.tree.items.iter() }
            .filter(|i| i.from == 0 && was.get(i.id).is_none())
            .min_by_key(|i| i.id);
        if let Some(i) = new.filter(|_| !first) {
            self.at = i.id;
        }
        if self.tree.get(self.at).is_none() {
            let place = was.items.iter().position(|i| i.id == self.at).unwrap_or(0);
            let last = self.tree.items.len().saturating_sub(1);
            let near = self.tree.items.get(place.min(last));
            self.at = near.map_or(0, |i| i.id);
        }
        self.show(self.at);
    }

    /// Opens what the item is in.
    fn show(&mut self, id: u64) {
        let over: Vec<u64> = self.tree.above(id).map(|a| a.id).collect();
        self.folded.retain(|f| !over.contains(f));
    }

    pub fn change(&mut self, c: &TodoChange) {
        self.ask("change", json!({"change": c}));
    }

    // ------------------------------------------------------------ going around

    pub fn step(&mut self, up: bool) {
        let rows: Vec<u64> = self.rows().iter().map(|i| i.id).collect();
        let at = rows.iter().position(|i| *i == self.at).unwrap_or(0);
        let to = if up { at.saturating_sub(1) } else { at + 1 };
        if let Some(id) = rows.get(to) {
            self.at = *id;
        }
    }

    /// Goes to the next one that wants something, from top to bottom and around.
    pub fn next_ask(&mut self) {
        let all: Vec<u64> = self.tree.need_you().map(|i| i.id).collect();
        let place = |id: u64| self.tree.items.iter().position(|i| i.id == id);
        let here = place(self.at);
        let after = all.iter().find(|id| place(**id) > here);
        if let Some(id) = after.or(all.first()).copied() {
            self.at = id;
            self.show(id);
        }
    }

    /// Folds the item, or goes to the one that it is in; or the other way round.
    pub fn fold(&mut self, shut: bool) {
        let Some(i) = self.chosen() else { return };
        let (id, parent) = (i.id, i.parent);
        let open = self.has_children(id) && !self.is_folded(id);
        if shut {
            if open {
                self.folded.insert(id);
            } else if parent != 0 {
                self.at = parent;
            }
        } else if open {
            self.step(false);
        } else {
            self.folded.remove(&id);
        }
    }

    // ------------------------------------------------------------ what the person does

    /// Adds one behind the item that is chosen, or in it.
    pub fn add(&mut self, title: &str, done_when: &str, within: bool) {
        let new = TodoNew {
            title: title.to_owned(),
            done_when: done_when.to_owned(),
            ..TodoNew::default()
        };
        let (parent, before) = match self.chosen() {
            Some(i) if within => (i.id, 0),
            Some(i) => (i.parent, self.after(i.id)),
            None => (0, 0),
        };
        self.change(&TodoChange::Add {
            parent,
            before,
            items: vec![new],
            session: String::new(),
        });
    }

    /// The next one beside it, or 0.
    fn after(&self, id: u64) -> u64 {
        let parent = self.tree.get(id).map_or(0, |i| i.parent);
        let mut beside = self.tree.children(parent).map(|i| i.id);
        beside.find(|i| *i == id);
        beside.next().unwrap_or(0)
    }

    /// Moves the item among those beside it.
    pub fn shift(&mut self, up: bool) {
        let Some(i) = self.chosen() else { return };
        let (id, parent) = (i.id, i.parent);
        let beside: Vec<u64> = self.tree.children(parent).map(|i| i.id).collect();
        let at = beside.iter().position(|b| *b == id).unwrap_or(0);
        let before = match (up, at) {
            (true, 0) => return,
            (true, _) => beside[at - 1],
            (false, _) if at + 1 >= beside.len() => return,
            (false, _) => beside.get(at + 2).copied().unwrap_or(0),
        };
        self.change(&TodoChange::Move { id, parent, before });
    }

    /// Puts it into the one over it, or out of the one it is in.
    pub fn nest(&mut self, deeper: bool) {
        let Some(i) = self.chosen() else { return };
        let (id, parent) = (i.id, i.parent);
        let c = if deeper {
            let over = self.tree.children(parent).map(|i| i.id);
            let Some(to) = over.take_while(|b| *b != id).last() else {
                return;
            };
            self.folded.remove(&to);
            TodoChange::Move {
                id,
                parent: to,
                before: 0,
            }
        } else {
            let Some(p) = self.tree.get(parent) else {
                return;
            };
            TodoChange::Move {
                id,
                parent: p.parent,
                before: self.after(p.id),
            }
        };
        self.change(&c);
    }

    /// Lets agents work, all of them or one alone.
    pub fn run(&mut self, one: bool) {
        let env = self.env.clone();
        let mut p = json!({"on": true, "env": env});
        if one {
            p["item"] = json!(self.at);
        }
        self.ask("run", p);
    }

    pub fn pause(&mut self) {
        self.ask("run", json!({"on": false}));
    }

    pub fn stop_one(&mut self) {
        self.ask("run", json!({"on": false, "item": self.at}));
    }

    pub fn at_once(&mut self, more: bool) {
        let n = self.tree.at_once.max(1);
        let n = if more { n + 1 } else { n - 1 };
        if n > 0 {
            self.ask("run", json!({"at_once": n}));
        }
    }

    pub fn say(&mut self, text: &str) {
        self.ask("say", json!({"id": self.at, "text": text}));
    }

    pub fn reply(&mut self, r: Reply) {
        let id = self.at;
        match r {
            Reply::Say(text) => self.say(&text),
            Reply::Write => {}
            Reply::Agree => self.change(&TodoChange::Agree { id }),
            Reply::Accept(suggestion) => self.change(&TodoChange::Accept {
                id,
                suggestion,
                mark: Some(FOLLOW_UPS_ARE),
            }),
            Reply::Dismiss(suggestion) => self.change(&TodoChange::Dismiss { id, suggestion }),
            Reply::Allow | Reply::Deny => {
                let Some(i) = self.chosen() else { return };
                let ask = i.ask.clone().unwrap_or_default();
                let command = Command::Answer {
                    id: ask.id,
                    decision: if r == Reply::Allow {
                        Decision::Once
                    } else {
                        Decision::Deny
                    },
                    feedback: String::new(),
                    rule: String::new(),
                    keep: Keep::Session,
                };
                let session = i.session.clone();
                self.asks.push(Ask::Command { session, command });
            }
        }
    }

    // ------------------------------------------------------------ what is said

    /// How all of it stands: `2 working, 1 needs you, up to 2 at once`.
    pub fn headline(&self) -> String {
        let t = &self.tree;
        let mut all = vec![t.line()];
        if t.pausing {
            all.push("pausing after this step, p again stops now".to_owned());
        } else if !t.running && !t.why.is_empty() {
            all.push(format!("paused: {}", first_line(&t.why, 80)));
        } else if !t.running && !t.items.is_empty() {
            all.push("paused".to_owned());
        } else if t.running && t.line().is_empty() {
            all.push("running, nothing to begin".to_owned());
        }
        if t.at_once > 1 {
            all.push(format!("up to {} at once", t.at_once));
        }
        all.retain(|w| !w.is_empty());
        all.join(", ")
    }

    /// A line for those who look at something else: what wants the person, if anything does.
    pub fn news(&self) -> Option<String> {
        let mut all = self.tree.need_you();
        let first = all.next()?;
        let more = all.count();
        let ask = first.ask.clone().unwrap_or_default();
        let what = first_line(&ask.text, 120);
        Some(match (more, ask.kind) {
            (0, AskKind::Done) => format!("{} may be done", first.title),
            (0, _) => format!("{} needs you: {what}", first.title),
            _ => format!("{} and {more} more need you", first.title),
        })
    }

    /// What the chosen item wants of the person.
    pub fn wants(&self) -> Option<Wants> {
        let i = self.chosen()?;
        let pick = |t: &str, r| (t.to_owned(), r);
        if let Some(a) = i.ask.as_ref().filter(|_| i.progress == Progress::NeedsYou) {
            let (head, replies) = match a.kind {
                AskKind::Question => {
                    let all = a.choices.iter();
                    let all = all.map(|c| pick(c, Reply::Say(c.clone())));
                    let mut all: Vec<_> = all.take(8).collect();
                    all.push(pick("write something else", Reply::Write));
                    ("asks:", all)
                }
                AskKind::Permission => (
                    "asks:",
                    vec![pick("yes", Reply::Allow), pick("no", Reply::Deny)],
                ),
                AskKind::Done if self.has_children(i.id) => {
                    ("is done?", vec![pick("yes, it's done", Reply::Agree)])
                }
                AskKind::Done => (
                    "is done?",
                    vec![
                        pick("yes, it's done", Reply::Agree),
                        pick("not yet, because…", Reply::Write),
                    ],
                ),
                AskKind::Stopped => (
                    "stopped:",
                    vec![
                        pick("go on", Reply::Say("Go on.".to_owned())),
                        pick("say something", Reply::Write),
                        pick("it's done", Reply::Agree),
                    ],
                ),
            };
            return Some(Wants {
                head: format!("{} {head}", i.title),
                text: a.text.clone(),
                replies,
            });
        }
        let s = i.suggestions.first()?;
        Some(Wants {
            head: format!("{} suggests:", i.title),
            text: match s.notes.as_str() {
                "" => s.title.clone(),
                n => format!("{}\n{n}", s.title),
            },
            replies: vec![
                pick("add it as a draft", Reply::Accept(s.id)),
                pick("leave it", Reply::Dismiss(s.id)),
            ],
        })
    }

    /// All there is to say of the chosen item, each with what it is.
    pub fn words(&self) -> Vec<(&'static str, String)> {
        let Some(i) = self.chosen() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut put = |what, text: String| {
            if !text.trim().is_empty() {
                out.push((what, text));
            }
        };
        put("Done when", i.done_when.clone());
        put("Notes", i.notes.clone());
        for s in &i.steps {
            put(if s.done { "✓" } else { "○" }, s.text.clone());
        }
        for l in &i.links {
            put("Attached", l.target.clone());
        }
        if i.progress == Progress::Blocked {
            put("Waits", waits_for(&self.tree, i));
        } else if i.progress == Progress::Done {
            put("Came of it", i.why.clone());
        }
        if let Some(from) = self.tree.get(i.from) {
            put("Came up in", from.title.clone());
        }
        put("Folder", i.folder.clone());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Todos {
        let mut t = Todos::default();
        let items = json!([
            {"id": 1, "title": "Shop", "mark": "incomplete"},
            {"id": 2, "parent": 1, "title": "Pay", "progress": "working", "done_when": "x",
             "steps": [{"text": "a", "done": true}, {"text": "b"}, {"text": "c"}]},
            {"id": 3, "parent": 1, "title": "Refunds", "progress": "needs_you", "session": "s",
             "ask": {"kind": "question", "id": "q", "text": "How long?", "choices": ["14", "30"]}},
            {"id": 4, "parent": 1, "title": "Mail", "done_when": "x"},
            {"id": 5, "title": "Photos", "progress": "blocked", "waits": 3},
            {"id": 6, "title": "Rest", "suggestions": [{"id": 9, "title": "More"}]},
        ]);
        let tree = json!({"rev": 1, "running": true, "at_once": 2, "next": 4, "items": items});
        t.answered(Ok(tree));
        t
    }

    fn asked(t: &mut Todos) -> Value {
        let a = t.asks.pop().expect("something asked");
        assert!(t.asks.is_empty());
        json!([a.request().0, a.request().1])
    }

    #[test]
    fn each_line_says_how_it_stands() {
        let mut t = tree();
        let all: Vec<_> = { t.tree.items.iter() }
            .map(|i| format!("{} {}", sign_of(i), facts_of(&t.tree, i).0))
            .collect();
        assert_eq!(
            all,
            [
                "◌ incomplete spec, 0 of 3 done",
                "● working, step 2 of 3",
                "? needs you",
                "○ next",
                "– waits for \"Refunds\"",
                "○ say when it's done, 1 suggestion",
            ]
        );
        assert_eq!(t.headline(), "1 working, 1 needs you, up to 2 at once");
        assert_eq!(t.news().unwrap(), "Refunds needs you: How long?");
        t.tree.running = false;
        t.tree.why = "No credits.".into();
        assert!(t.headline().contains("paused: No credits."));
    }

    #[test]
    fn the_keys_go_through_what_is_in_view() {
        let mut t = tree();
        assert_eq!(t.at, 1);
        t.fold(true);
        assert_eq!(t.rows().len(), 3);
        t.step(false);
        assert_eq!(t.at, 5);
        t.next_ask();
        assert_eq!((t.at, t.rows().len()), (3, 6), "it is opened for that");
        t.fold(true);
        assert_eq!(t.at, 1);
        t.fold(false);
        assert_eq!(t.at, 2);
    }

    #[test]
    fn what_the_person_does_goes_to_the_server() {
        let mut t = tree();
        t.at = 3;
        let w = t.wants().unwrap();
        assert_eq!(
            (w.head.as_str(), w.replies.len()),
            ("Refunds asks:", 3),
            "two answers, and one of their own"
        );
        t.reply(w.replies[1].1.clone());
        assert_eq!(asked(&mut t), json!(["todo.say", {"id": 3, "text": "30"}]));
        t.add("New", "", false);
        assert_eq!(
            asked(&mut t)[1]["change"],
            json!({"do": "add", "parent": 1, "before": 4, "items": [{"title": "New", "mark": "ready"}]})
        );
        t.shift(false);
        assert_eq!(asked(&mut t)[1]["change"]["before"], 0);
        t.shift(true);
        assert_eq!(asked(&mut t)[1]["change"]["before"], 2);
        t.nest(true);
        assert_eq!(asked(&mut t)[1]["change"]["parent"], 2);
        t.nest(false);
        let c = &asked(&mut t)[1]["change"];
        assert_eq!((&c["parent"], &c["before"]), (&json!(0), &json!(5)));
        t.at = 6;
        let w = t.wants().unwrap();
        assert_eq!(w.replies[0].1, Reply::Accept(9));
        t.at = 1;
        t.nest(true);
        assert!(t.asks.is_empty(), "nothing is over it");
        // A new one is what the person looks at.
        let mut next = t.tree.clone();
        next.rev = 2;
        next.items.push(TodoItem {
            id: 7,
            title: "New".into(),
            ..TodoItem::default()
        });
        t.answered(Ok(serde_json::to_value(&next).unwrap()));
        assert_eq!(t.at, 7);
        t.answered(Err("No.".into()));
        assert_eq!((t.wrong.as_str(), t.tree.rev), ("No.", 2));
    }
}
