//! The todo tree in the window: what of it shows, and what its owner does to it. The server keeps
//! the tree, and [`cheaphand_protocol::TodoTree`] knows its rules. Nothing of it shows as long as it
//! is empty and nobody asked for it.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use cheaphand_protocol::{Mark, Progress, Refused, TodoChange, TodoItem, TodoNew, TodoTree};
use cheaphand_view::todo::TodoWish;
use serde_json::{Value, json};
use tca::Effect;

use crate::aside::{Offer, Palette, Purpose, listed};
use crate::beside::What;
use crate::desk::{Action, Desk, Desking, Talk};

/// What of it is in view in place of the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shows {
    Tree,
    /// All that wants something of the person.
    Needs,
    /// One item. Its chat stands beside it once there is one.
    Item(u64),
}

/// A line of the tree that shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    /// Where it stands in the tree's items.
    pub at: usize,
    pub depth: usize,
    /// Whether something is in it, and whether that shows.
    pub under: bool,
    pub open: bool,
    /// How many of those in it that nothing is in are done, and how many there are.
    pub done: usize,
    pub all: usize,
}

/// An item that is being written: a new one with no `id`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Form {
    pub id: u64,
    pub parent: u64,
    pub mark: Mark,
    pub title: String,
    pub done_when: String,
    pub notes: String,
}

/// An item that an agent proposes, as its reader has it by now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Planned {
    pub depth: usize,
    pub title: String,
    pub done_when: String,
    pub notes: String,
    pub on: bool,
}

/// What the agent of a session proposes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub parent: u64,
    pub items: Vec<Planned>,
    /// It shows, and isn't only told of.
    pub open: bool,
    /// The one whose words are being changed.
    pub edits: Option<usize>,
    /// What it was made of.
    of: Vec<TodoNew>,
}

impl Plan {
    fn new(parent: u64, of: &[TodoNew]) -> Self {
        fn flat(items: &[TodoNew], depth: usize, out: &mut Vec<Planned>) {
            for i in items {
                out.push(Planned {
                    depth,
                    title: i.title.clone(),
                    done_when: i.done_when.clone(),
                    notes: i.notes.clone(),
                    on: true,
                });
                flat(&i.items, depth + 1, out);
            }
        }
        let mut items = Vec::new();
        flat(of, 0, &mut items);
        Self {
            parent,
            items,
            open: true,
            edits: None,
            of: of.to_vec(),
        }
    }

    pub fn picked(&self) -> usize {
        self.items.iter().filter(|i| i.on).count()
    }

    /// Where what is in the item at `at` ends.
    fn end(&self, at: usize) -> usize {
        let deeper = |i: &&Planned| i.depth > self.items[at].depth;
        at + 1 + self.items[at + 1..].iter().take_while(deeper).count()
    }

    /// Those that are wanted. What was in one that isn't goes up to where that would have stood.
    pub fn wanted(&self, mark: Mark) -> Vec<TodoNew> {
        fn take(
            from: &mut std::iter::Peekable<std::vec::IntoIter<(usize, TodoNew)>>,
            depth: usize,
        ) -> Vec<TodoNew> {
            let mut out = Vec::new();
            while let Some((_, mut i)) = from.next_if(|i| i.0 >= depth) {
                i.items = take(from, depth + 1);
                out.push(i);
            }
            out
        }
        let mut lifts: Vec<usize> = Vec::new();
        let mut flat = Vec::new();
        for i in &self.items {
            lifts.retain(|d| *d < i.depth);
            if i.on {
                flat.push((
                    i.depth - lifts.len(),
                    TodoNew {
                        title: i.title.clone(),
                        done_when: i.done_when.clone(),
                        notes: i.notes.clone(),
                        mark,
                        items: Vec::new(),
                    },
                ));
            } else {
                lifts.push(i.depth);
            }
        }
        take(&mut flat.into_iter().peekable(), 0)
    }
}

/// What is done to a plan before it is added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Planning {
    /// Shows it, or only that there is one.
    Open(bool),
    Pick(usize),
    Edit(Option<usize>),
    Words {
        title: String,
        done_when: String,
    },
    /// Moves one with what is in it past the one before or after it there.
    Shift {
        at: usize,
        back: bool,
    },
    /// Adds those that are wanted, marked like this.
    Add(Mark),
    /// They aren't wanted.
    Leave,
}

/// What the keys do in the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
    First,
    Last,
    /// Into what is in it, or out of it.
    In,
    Out,
}

/// Something about the todo tree.
#[derive(Debug, Clone)]
pub enum Todoing {
    /// Shows the tree, or closes it again.
    Toggle,
    Show(Shows),
    /// Back to the conversation.
    Close,
    /// The tree as the server has it, which was asked for; and after a change, which may have been
    /// refused.
    Read(Result<Value, String>),
    Changed(Result<Value, String>),
    Pick(u64),
    Step(Step),
    Fold(u64),
    /// Opens an item with its chat, if it has one.
    Open(u64),
    /// Opens its chat, which is made if there is none.
    Chat(u64),
    /// In a narrow window: the item's words and not its chat.
    Words(bool),
    Change(TodoChange),
    /// One after the other, where the second is only possible after the first.
    Both(TodoChange, TodoChange),
    /// Moves it past the one before or after it, where it is.
    Shift {
        id: u64,
        back: bool,
    },
    /// Begins those that are ready, one after another, until it is paused.
    Run(bool),
    /// Has only this one worked on, or stopped.
    RunOne {
        id: u64,
        on: bool,
    },
    AtOnce(u64),
    Say {
        id: u64,
        text: String,
    },
    /// Answers what its agent wants to run.
    Allow {
        id: u64,
        yes: bool,
    },
    /// Something is written to this one.
    Write(Option<u64>),
    /// Asks what to do with an item, or one thing about it.
    Ask(Purpose, String),
    Form(Option<Form>),
    /// Keeps what was written. With `more` another one can be written after it.
    Save {
        form: Form,
        more: bool,
    },
    Plan(String, Planning),
    /// Has the agent of a session write what was worked out as items; with no name that of the chat
    /// beside the one in view, or its own.
    Propose(String),
    /// Something was passed on, or why it wasn't.
    Told(Result<Value, String>),
    /// A new chat that works out what is to be built, for this item or for the top with 0.
    PlanIn(u64),
}

impl From<TodoWish> for Todoing {
    fn from(w: TodoWish) -> Self {
        match w {
            TodoWish::Show => Self::Show(Shows::Tree),
            TodoWish::Add(title) => Self::Form(Some(Form {
                title,
                ..Form::default()
            })),
            TodoWish::This(session) => Self::Ask(Purpose::Adopt, session),
            TodoWish::Propose(session) => Self::Propose(session),
        }
    }
}

/// All that the window knows of the tree.
#[derive(Default)]
pub struct Todo {
    pub tree: Rc<TodoTree>,
    pub shows: Option<Shows>,
    /// The item that the keys are at.
    pub at: u64,
    folded: HashSet<u64>,
    pub lines: Rc<Vec<Line>>,
    pub form: Option<Form>,
    /// The item that something is written to.
    pub writes: Option<u64>,
    pub words: bool,
    pub plans: HashMap<String, Plan>,
    /// The last number that an item had when one was added, which the keys go to once it is there.
    adds: Option<u64>,
    /// What was refused, for which there are ways on.
    refused: Option<(Refused, TodoChange)>,
}

impl Todo {
    /// Whether it shows among the sessions.
    pub fn is_there(&self) -> bool {
        !self.tree.items.is_empty() || self.shows.is_some()
    }

    /// The items that show, with what a line says of those in it.
    fn lay(&mut self) {
        let items = &self.tree.items;
        let mut depths: Vec<usize> = Vec::with_capacity(items.len());
        let mut over: Vec<u64> = Vec::new();
        for i in items {
            while over.last().is_some_and(|o| *o != i.parent) {
                over.pop();
            }
            depths.push(over.len());
            over.push(i.id);
        }
        // From the last to the first, each tells those that it is in.
        let mut counts = vec![(0, 0); items.len()];
        let mut sums: Vec<(usize, usize)> = Vec::new();
        for at in (0..items.len()).rev() {
            let depth = depths[at];
            sums.resize(sums.len().max(depth + 2), (0, 0));
            let under = std::mem::take(&mut sums[depth + 1]);
            let holds = depths.get(at + 1).is_some_and(|d| *d > depth);
            counts[at] = under;
            let own = match (holds, items[at].progress) {
                (true, _) => under,
                (_, Progress::Dropped) => (0, 0),
                (_, p) => (usize::from(p == Progress::Done), 1),
            };
            sums[depth].0 += own.0;
            sums[depth].1 += own.1;
        }
        let mut hidden = usize::MAX;
        let mut lines = Vec::with_capacity(items.len());
        for (at, i) in items.iter().enumerate() {
            let depth = depths[at];
            if depth > hidden {
                continue;
            }
            let under = depths.get(at + 1).is_some_and(|d| *d > depth);
            let open = !self.folded.contains(&i.id);
            hidden = if under && !open { depth } else { usize::MAX };
            lines.push(Line {
                at,
                depth,
                under,
                open,
                done: counts[at].0,
                all: counts[at].1,
            });
        }
        self.lines = Rc::new(lines);
    }

    fn line_of(&self, id: u64) -> Option<usize> {
        let is = |l: &Line| self.tree.items[l.at].id == id;
        self.lines.iter().position(is)
    }

    /// Where the keys are among the lines.
    pub fn at_line(&self) -> Option<usize> {
        self.line_of(self.at)
    }

    /// A server that began anew may count from the start.
    pub(crate) fn anew(&mut self) {
        Rc::make_mut(&mut self.tree).rev = 0;
    }

    fn take(&mut self, tree: TodoTree) {
        if tree.rev < self.tree.rev {
            return;
        }
        // The keys stay near where they were when that one is gone.
        let near = self.at_line();
        self.tree = Rc::new(tree);
        let there: HashSet<u64> = self.tree.items.iter().map(|i| i.id).collect();
        self.folded.retain(|f| there.contains(f));
        self.lay();
        if let Some(had) = self.adds
            && let Some(new) = there.iter().max().filter(|n| **n > had)
        {
            (self.at, self.adds) = (*new, None);
        }
        if !there.contains(&self.at) {
            let near = near.unwrap_or(0).min(self.lines.len().saturating_sub(1));
            let line = self.lines.get(near);
            self.at = line.map_or(0, |l| self.tree.items[l.at].id);
        }
        if let Some(Shows::Item(id)) = self.shows
            && !there.contains(&id)
        {
            self.shows = Some(Shows::Tree);
        }
        self.writes = self.writes.filter(|w| there.contains(w));
        self.form.take_if(|f| f.id != 0 && !there.contains(&f.id));
    }

    fn step(&mut self, to: Step) {
        let Some(at) = self.at_line() else {
            let first = self.lines.first();
            self.at = first.map_or(0, |l| self.tree.items[l.at].id);
            return;
        };
        let l = self.lines[at];
        let last = self.lines.len() - 1;
        let to = match to {
            Step::Up => at.saturating_sub(1),
            Step::Down => (at + 1).min(last),
            Step::First => 0,
            Step::Last => last,
            Step::In if l.under && !l.open => return self.fold(self.at),
            Step::In if l.under => at + 1,
            Step::Out if l.under && l.open => return self.fold(self.at),
            Step::Out => {
                let over = |i: &usize| self.lines[*i].depth < l.depth;
                (0..at).rev().find(over).unwrap_or(at)
            }
            Step::In => at,
        };
        self.at = self.tree.items[self.lines[to].at].id;
    }

    fn fold(&mut self, id: u64) {
        if !self.folded.remove(&id) {
            self.folded.insert(id);
        }
        self.lay();
        if self.at_line().is_none() {
            self.at = id;
        }
    }

    /// The item before or after this one right in the same, and the one after that.
    fn beside(&self, id: u64, back: bool) -> Option<TodoChange> {
        let parent = self.tree.get(id)?.parent;
        let all: Vec<u64> = self.tree.children(parent).map(|i| i.id).collect();
        let at = all.iter().position(|i| *i == id)?;
        let before = if back {
            *all.get(at.checked_sub(1)?)?
        } else {
            all.get(at + 1)?;
            all.get(at + 2).copied().unwrap_or(0)
        };
        Some(TodoChange::Move { id, parent, before })
    }

    /// Keeps the plans in step with what the agents of the sessions propose.
    fn mind_plans<'a>(
        &mut self,
        chats: impl Iterator<Item = (&'a str, Option<&'a (u64, Vec<TodoNew>)>)>,
    ) {
        for (session, now) in chats {
            let had = self.plans.get(session);
            match now {
                None if had.is_some() => drop(self.plans.remove(session)),
                Some((parent, items))
                    if had.is_none_or(|p| p.of != *items || p.parent != *parent) =>
                {
                    self.plans
                        .insert(session.to_owned(), Plan::new(*parent, items));
                }
                _ => {}
            }
        }
    }
}

impl Desk {
    /// The item that a talk is the chat of.
    pub fn item_of(&self, t: &Talk) -> Option<&TodoItem> {
        let tree = &self.todo.tree;
        if t.todo != 0 {
            return tree.get(t.todo);
        }
        let s = t.chat.session.as_str();
        let is = |i: &&TodoItem| i.session == s;
        tree.items.iter().find(is).filter(|_| !s.is_empty())
    }

    /// The item in view, alone or with its chat.
    pub fn item_in_view(&self) -> Option<&TodoItem> {
        match self.todo.shows {
            Some(Shows::Item(id)) => self.todo.tree.get(id),
            Some(_) => None,
            None => self.item_of(self.in_view()),
        }
    }

    /// The plan that shows, and the session whose agent proposes it: that of the chat beside the one
    /// in view, or its own.
    pub fn plan_in_view(&self) -> Option<(&str, &Plan)> {
        let t = self.in_view();
        let beside = t.beside.as_ref().map(|b| b.chat.session.as_str());
        let all = beside.into_iter().chain([t.chat.session.as_str()]);
        let of = |s| Some((s, self.todo.plans.get(s)?));
        all.filter(|s| !s.is_empty()).find_map(of)
    }

    /// The chat whose agent is asked for items: the one beside, or the one in view.
    fn chat_to_ask(&self) -> String {
        let t = self.in_view();
        let beside = t.beside.as_ref().filter(|b| b.what == What::Intent);
        let c = beside.map_or(&t.chat, |b| &b.chat);
        if c.has_talk() {
            c.session.clone()
        } else {
            String::new()
        }
    }

    pub(crate) fn mind_todo(&mut self) {
        let mut todo = std::mem::take(&mut self.todo);
        let chats = self.talks.iter().flat_map(|t| {
            let beside = [&t.beside, &t.aside, &t.worked].into_iter().flatten();
            beside.map(|b| &b.chat).chain([&t.chat])
        });
        let chats = chats.filter(|c| !c.session.is_empty());
        todo.mind_plans(chats.map(|c| (c.session.as_str(), c.proposed.as_ref())));
        self.todo = todo;
    }

    /// The item that the box over the window is about, or the session that is to become one.
    fn asked_of(&self) -> u64 {
        let of = self.palette.as_ref().map(|p| p.of.parse().ok());
        of.flatten().unwrap_or(0)
    }

    /// Why something was refused, for the box that offers ways on.
    pub fn why_refused(&self) -> String {
        let why = self.todo.refused.as_ref();
        why.map(|w| w.0.to_string()).unwrap_or_default()
    }

    /// What the box offers that is about the todo tree.
    pub(crate) fn todo_offers(&self, p: &Palette, want: &str) -> Vec<Offer> {
        let id = self.asked_of();
        let tree = &self.todo.tree;
        let change = |c: TodoChange| Action::Todo(Todoing::Change(c));
        let ask = |p: Purpose| Action::Todo(Todoing::Ask(p, id.to_string()));
        let into = |go: &dyn Fn(u64) -> Action, but: &dyn Fn(&TodoItem) -> bool, top: &str| {
            let mut out = Vec::new();
            if !top.is_empty() && "the top".contains(want) {
                out.push(offer("The top", top, go(0)));
            }
            let fits = |i: &&TodoItem| !but(i) && i.title.to_lowercase().contains(want);
            for i in tree.items.iter().filter(fits).take(50) {
                let mut over: Vec<&str> = tree.above(i.id).map(|a| a.title.as_str()).collect();
                over.reverse();
                out.push(offer(&i.title, &over.join(" / "), go(i.id)));
            }
            out
        };
        match p.purpose {
            Purpose::Item => {
                let Some(i) = tree.get(id) else {
                    return Vec::new();
                };
                let over = i.progress.over();
                let mut all = vec![
                    ("Open", "", Action::Todo(Todoing::Open(id))),
                    (
                        if i.session.is_empty() {
                            "Start a chat about it"
                        } else {
                            "Go to its chat"
                        },
                        "to work it out, or to steer it",
                        Action::Todo(Todoing::Chat(id)),
                    ),
                ];
                if i.progress == Progress::Working {
                    all.push((
                        "Stop it",
                        "",
                        Action::Todo(Todoing::RunOne { id, on: false }),
                    ));
                } else if !over && i.mark == Mark::Ready && tree.children(id).next().is_none() {
                    let hint = "only this one, also while the rest is paused";
                    all.push((
                        "Run it now",
                        hint,
                        Action::Todo(Todoing::RunOne { id, on: true }),
                    ));
                }
                for m in Mark::ALL.into_iter().filter(|m| *m != i.mark && !over) {
                    let change = TodoChange::Mark {
                        id,
                        mark: m,
                        within: false,
                    };
                    let name = match m {
                        Mark::Ready => "Mark as ready",
                        Mark::Draft => "Mark as a draft",
                        Mark::Incomplete => "Mark as an incomplete spec",
                    };
                    all.push((name, m.about(), Action::Todo(Todoing::Change(change))));
                }
                let drafts = tree
                    .span(id)
                    .is_some_and(|s| tree.items[s].iter().skip(1).any(|c| c.mark == Mark::Draft));
                if drafts {
                    all.push((
                        "Mark all in it as ready",
                        "its drafts, and it with them",
                        change(TodoChange::Mark {
                            id,
                            mark: Mark::Ready,
                            within: true,
                        }),
                    ));
                }
                let new = Form {
                    parent: id,
                    ..Form::default()
                };
                all.push((
                    "Add an item in it",
                    "",
                    Action::Todo(Todoing::Form(Some(new))),
                ));
                all.push((
                    "Edit",
                    "its title and when it's done",
                    Action::Todo(Todoing::Form(Some(Form::of(i)))),
                ));
                all.push((
                    "Attach a link",
                    "a ticket, a review, a file",
                    ask(Purpose::ItemLink),
                ));
                all.push(("Move into another", "or to the top", ask(Purpose::ItemInto)));
                match i.progress {
                    Progress::Blocked => {
                        all.push(("It waits no more", "", change(TodoChange::Unblock { id })))
                    }
                    _ if !over => all.push((
                        "It waits for something",
                        "another item, or what you write",
                        ask(Purpose::ItemWaits),
                    )),
                    _ => {}
                }
                if over {
                    all.push(("Open it again", "", change(TodoChange::Reopen { id })));
                } else {
                    all.push(("It's done", "", change(TodoChange::Agree { id })));
                    all.push((
                        "Drop it",
                        "it isn't to be done",
                        change(TodoChange::Drop { id }),
                    ));
                }
                if !i.session.is_empty() {
                    let name = if i.shown {
                        "Take its chat out of the sessions"
                    } else {
                        "Show its chat among the sessions"
                    };
                    all.push((name, "", change(TodoChange::Show { id, on: !i.shown })));
                }
                all.push(("Remove", "asks first", ask(Purpose::ItemGone)));
                listed(all, want)
            }
            Purpose::ItemGone => {
                let within = tree.span(id).map_or(0, |s| s.len() - 1);
                let hint = match within {
                    0 => "its chat stays, as a session".to_owned(),
                    n => format!("with {} in it", cheaphand_text::plural(n, "item")),
                };
                let gone = change(TodoChange::Remove { id });
                let all = vec![
                    ("Keep it", "", Action::Palette(None)),
                    ("Remove it", hint.as_str(), gone),
                ];
                listed(all, want)
            }
            Purpose::ItemInto => {
                let to = |parent| {
                    change(TodoChange::Move {
                        id,
                        parent,
                        before: 0,
                    })
                };
                let within = tree.span(id).unwrap_or_default();
                let within: HashSet<u64> = tree.items[within].iter().map(|i| i.id).collect();
                let own = tree.get(id).map_or(0, |i| i.parent);
                let but = |i: &TodoItem| within.contains(&i.id) || i.id == own;
                into(&to, &but, if own == 0 { "" } else { "in no other item" })
            }
            Purpose::ItemWaits => {
                let on = |on| {
                    change(TodoChange::Block {
                        id,
                        on,
                        why: String::new(),
                    })
                };
                let mut out = into(
                    &on,
                    &|i| tree.may_wait(id, i.id).is_err() || i.progress.over(),
                    "",
                );
                let why = p.text.trim();
                if !why.is_empty() {
                    let go = TodoChange::Block {
                        id,
                        on: 0,
                        why: why.to_owned(),
                    };
                    out.push(offer(why, "something outside this tree", change(go)));
                }
                out
            }
            Purpose::ItemLink => {
                let target = p.text.trim().to_owned();
                if target.is_empty() {
                    return Vec::new();
                }
                let label = target.clone();
                vec![offer(&label, "", change(TodoChange::Attach { id, target }))]
            }
            Purpose::Adopt => {
                let session = p.of.clone();
                let go = |parent| {
                    change(TodoChange::Adopt {
                        session: session.clone(),
                        parent,
                        mark: None,
                    })
                };
                into(&go, &|i| i.progress.over(), "an item of its own")
            }
            Purpose::Refused => self.ways_on(want),
            _ => Vec::new(),
        }
    }

    /// What can be done where a mark or a place was refused.
    fn ways_on(&self, want: &str) -> Vec<Offer> {
        let Some((why, wanted)) = &self.todo.refused else {
            return Vec::new();
        };
        let tree = &self.todo.tree;
        let go = |c: TodoChange| Action::Todo(Todoing::Change(c));
        // What was wanted, after something that makes it possible.
        let after = |c: TodoChange| Action::Todo(Todoing::Both(c, wanted.clone()));
        let mark = |id, mark| TodoChange::Mark {
            id,
            mark,
            within: false,
        };
        let mut out = Vec::new();
        match (why, wanted) {
            (Refused::InDefined { parent, .. }, TodoChange::Mark { id, .. }) => {
                let draft = go(mark(*id, Mark::Draft));
                out.push(offer(
                    "Make it a draft instead",
                    "no agent begins it",
                    draft,
                ));
                let over = tree.get(*id).map_or(0, |i| i.parent);
                if tree.may_mark(over, Mark::Incomplete).is_ok() {
                    let both = after(mark(over, Mark::Incomplete));
                    out.push(offer(&format!("Mark \"{parent}\" as one too"), "", both));
                }
                let top = after(TodoChange::Move {
                    id: *id,
                    parent: 0,
                    before: 0,
                });
                out.push(offer("Move it to the top", "and mark it there", top));
            }
            (Refused::InDefined { parent, .. }, TodoChange::Move { id, parent: to, .. }) => {
                let draft = after(mark(*id, Mark::Draft));
                out.push(offer(
                    "Make it a draft, and move it",
                    "no agent begins it",
                    draft,
                ));
                if tree.may_mark(*to, Mark::Incomplete).is_ok() {
                    let both = after(mark(*to, Mark::Incomplete));
                    let label = format!("Mark \"{parent}\" as one too");
                    out.push(offer(&label, "and move it", both));
                }
            }
            (Refused::HoldsIncomplete { .. }, TodoChange::Mark { id, .. }) => {
                for c in tree.children(*id).filter(|c| c.mark == Mark::Incomplete) {
                    let about = format!("Look at \"{}\"", c.title);
                    out.push(offer(
                        &about,
                        "it is still being worked out",
                        Action::Todo(Todoing::Open(c.id)),
                    ));
                }
            }
            _ => {}
        }
        out.push(offer("Leave it as it is", "", Action::Palette(None)));
        out.retain(|o| o.label.to_lowercase().contains(want));
        out
    }

    /// Has this item in view, whose chat isn't.
    fn show_item(&mut self, id: u64) {
        self.leaves_pages();
        self.todo.shows = Some(Shows::Item(id));
        self.todo.at = id;
        self.todo.words = true;
    }
}

fn offer(label: &str, hint: &str, go: Action) -> Offer {
    Offer {
        label: label.to_owned(),
        hint: hint.to_owned(),
        icon: "",
        group: None,
        go: vec![go],
    }
}

impl Form {
    pub fn of(i: &TodoItem) -> Self {
        Self {
            id: i.id,
            parent: i.parent,
            mark: i.mark,
            title: i.title.clone(),
            done_when: i.done_when.clone(),
            notes: i.notes.clone(),
        }
    }

    fn change(self, tree: &TodoTree, after: u64) -> TodoChange {
        if self.id != 0 {
            return TodoChange::Edit {
                id: self.id,
                title: Some(self.title),
                done_when: Some(self.done_when),
                notes: Some(self.notes),
            };
        }
        // It comes after the one that the keys are at, if that is in the same.
        let all: Vec<u64> = tree.children(self.parent).map(|i| i.id).collect();
        let at = all.iter().position(|i| *i == after);
        let before = at.and_then(|at| all.get(at + 1)).copied().unwrap_or(0);
        TodoChange::Add {
            parent: self.parent,
            before,
            items: vec![TodoNew {
                title: self.title,
                done_when: self.done_when,
                notes: self.notes,
                mark: self.mark,
                items: Vec::new(),
            }],
            session: String::new(),
        }
    }
}

impl Desking {
    /// Has the server tell the tree, and when it changes.
    pub(crate) fn read_todo(&self) -> Effect<Action> {
        let answer = self.call("", "todo.read", json!({}));
        let read = async move { Action::Todo(Todoing::Read(answer.await)) };
        Effect::future(read).cancellable("todo".to_owned(), true)
    }

    fn todo_call(&self, method: &str, params: Value) -> Effect<Action> {
        let answer = self.call("", method, params);
        Effect::future(async move { Action::Todo(Todoing::Changed(answer.await)) })
    }

    fn change_todo(&self, d: &mut Desk, change: TodoChange) -> Effect<Action> {
        let tree = &d.todo.tree;
        let may = match &change {
            TodoChange::Mark {
                id,
                mark,
                within: false,
            } => tree.may_mark(*id, *mark),
            TodoChange::Move { id, parent, .. } => tree.may_move(*id, *parent),
            _ => Ok(()),
        };
        match may {
            Err(why @ (Refused::InDefined { .. } | Refused::HoldsIncomplete { .. })) => {
                d.todo.refused = Some((why, change));
                d.palette = Some(Palette {
                    purpose: Purpose::Refused,
                    of: String::new(),
                    text: String::new(),
                    at: 0,
                });
                return Effect::none();
            }
            Err(why) => {
                d.in_view_mut().chat.flash(why.to_string());
                return Effect::none();
            }
            Ok(()) => {}
        }
        self.todo_call("todo.change", json!({"change": change}))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm for each thing that can be done"
    )]
    pub(crate) fn with_todo(&self, d: &mut Desk, it: Todoing) -> Effect<Action> {
        match it {
            Todoing::Toggle if d.todo.shows.is_some() => d.todo.shows = None,
            Todoing::Toggle | Todoing::Show(Shows::Tree) => {
                if let Some(i) = d.item_in_view() {
                    d.todo.at = i.id;
                }
                d.leaves_pages();
                d.todo.shows = Some(Shows::Tree);
                if d.todo.at_line().is_none() {
                    d.todo.step(Step::First);
                }
                return self.read_todo();
            }
            Todoing::Show(Shows::Item(id)) => d.show_item(id),
            Todoing::Show(it) => {
                d.leaves_pages();
                d.todo.shows = Some(it);
            }
            Todoing::Close => d.todo.shows = None,
            // One that knows nothing of it has no tree.
            Todoing::Read(answer) => {
                if let Some(tree) = answer.ok().and_then(tree_of) {
                    d.todo.take(tree);
                }
            }
            Todoing::Changed(answer) => match answer {
                Ok(v) => {
                    if let Some(tree) = tree_of(v) {
                        d.todo.take(tree);
                    }
                }
                Err(why) => d.in_view_mut().chat.flash(why),
            },
            Todoing::Pick(id) => d.todo.at = id,
            Todoing::Step(to) => d.todo.step(to),
            Todoing::Fold(id) => d.todo.fold(id),
            Todoing::Words(on) => d.todo.words = on,
            Todoing::Open(id) => {
                let Some(i) = d.todo.tree.get(id) else {
                    return Effect::none();
                };
                let (session, folder) = (i.session.clone(), i.folder.clone());
                if session.is_empty() {
                    d.show_item(id);
                } else {
                    self.go(d, &session, &folder);
                    d.todo.at = id;
                    d.todo.words = true;
                }
            }
            Todoing::Chat(id) => {
                let Some(i) = d.todo.tree.get(id) else {
                    return Effect::none();
                };
                let session = i.session.clone();
                if session.is_empty() {
                    self.talk_about(d, id);
                } else {
                    let folder = i.folder.clone();
                    self.go(d, &session, &folder);
                }
                d.todo.at = id;
                d.todo.words = false;
            }
            Todoing::Change(change) => return self.change_todo(d, change),
            Todoing::Both(first, second) => {
                let first = self.call("", "todo.change", json!({"change": first}));
                let server = self.world.server.clone();
                return Effect::future(async move {
                    let mut answer = first.await;
                    if answer.is_ok() {
                        let second = json!({"change": second});
                        answer = server.call("", "todo.change", second).await;
                    }
                    Action::Todo(Todoing::Changed(answer))
                });
            }
            Todoing::Shift { id, back } => {
                if let Some(change) = d.todo.beside(id, back) {
                    return self.change_todo(d, change);
                }
            }
            Todoing::Run(on) => {
                let mut params = json!({"on": on});
                if on {
                    params["env"] = json!(d.env());
                }
                return self.todo_call("todo.run", params);
            }
            Todoing::RunOne { id, on } => {
                let mut params = json!({"on": on, "item": id});
                if on {
                    params["env"] = json!(d.env());
                }
                return self.todo_call("todo.run", params);
            }
            Todoing::AtOnce(n) => {
                let on = d.todo.tree.running;
                return self.todo_call("todo.run", json!({"on": on, "at_once": n.max(1)}));
            }
            Todoing::Say { id, text } => {
                d.todo.writes = None;
                if !text.trim().is_empty() {
                    return self.todo_call("todo.say", json!({"id": id, "text": text.trim()}));
                }
            }
            Todoing::Allow { id, yes } => {
                let Some(i) = d.todo.tree.get(id) else {
                    return Effect::none();
                };
                let asked = i.ask.as_ref().map(|a| a.id.clone());
                let decision = if yes { "once" } else { "deny" };
                let params = json!({"session": i.session, "id": asked, "decision": decision});
                let answer = self.call("", "session.answer", params);
                return Effect::future(async move { Action::Todo(Todoing::Told(answer.await)) });
            }
            Todoing::Write(id) => d.todo.writes = id,
            Todoing::Ask(purpose, of) => {
                if let Ok(id) = of.parse() {
                    d.todo.at = id;
                }
                d.palette = Some(Palette {
                    purpose,
                    of,
                    text: String::new(),
                    at: 0,
                });
            }
            Todoing::Form(form) => {
                if form.is_some() && d.todo.shows.is_none() && d.item_in_view().is_none() {
                    d.leaves_pages();
                    d.todo.shows = Some(Shows::Tree);
                }
                d.todo.form = form;
            }
            Todoing::Save { form, more } => {
                if form.title.trim().is_empty() {
                    // Enter in an empty box does nothing, and a press of the button ends it.
                    d.todo.form.take_if(|_| !more);
                    return Effect::none();
                }
                let next = more.then(|| Form {
                    parent: form.parent,
                    mark: form.mark,
                    ..Form::default()
                });
                let after = d.todo.at;
                if form.id == 0 {
                    d.todo.adds = Some(d.todo.tree.items.iter().map(|i| i.id).max().unwrap_or(0));
                }
                let change = form.change(&d.todo.tree, after);
                d.todo.form = next;
                return self.change_todo(d, change);
            }
            Todoing::Plan(session, it) => return self.with_plan(d, &session, it),
            Todoing::Propose(session) => {
                let session = if session.is_empty() {
                    d.chat_to_ask()
                } else {
                    session
                };
                if session.is_empty() {
                    let why = "Nothing was said yet that items could be made of.";
                    d.in_view_mut().chat.flash(why);
                    return Effect::none();
                }
                let answer = self.call("", "todo.propose", json!({"session": session}));
                return Effect::future(async move { Action::Todo(Todoing::Told(answer.await)) });
            }
            Todoing::Told(answer) => {
                if let Err(why) = answer {
                    d.in_view_mut().chat.flash(why);
                }
            }
            Todoing::PlanIn(id) => {
                if id == 0 {
                    d.todo.shows = None;
                    self.new_talk(d, None, "", "");
                    // What it is about is still to be written.
                    d.fills("/intent ");
                } else {
                    return self.with_todo(d, Todoing::Chat(id));
                }
            }
        }
        Effect::none()
    }

    /// Opens a chat about an item that has none yet.
    fn talk_about(&self, d: &mut Desk, id: u64) {
        let open = |t: &&Talk| t.todo == id;
        if let Some(talk) = d.talks.iter().find(open).map(|t| t.id) {
            return d.show(talk);
        }
        let talk = d.make_about(id);
        self.begin(d, talk, "");
        d.show(talk);
        self.let_go(d);
    }

    fn with_plan(&self, d: &mut Desk, session: &str, it: Planning) -> Effect<Action> {
        let Some(p) = d.todo.plans.get_mut(session) else {
            return Effect::none();
        };
        match it {
            Planning::Open(on) => p.open = on,
            Planning::Pick(at) => {
                let end = p.end(at);
                let on = !p.items[at].on;
                // What is in it goes along.
                p.items[at..end].iter_mut().for_each(|i| i.on = on);
            }
            Planning::Edit(at) => p.edits = at,
            Planning::Words { title, done_when } => {
                if let Some(i) = p.edits.take().and_then(|at| p.items.get_mut(at)) {
                    if !title.trim().is_empty() {
                        i.title = title.trim().to_owned();
                    }
                    i.done_when = done_when.trim().to_owned();
                }
            }
            Planning::Shift { at, back } => {
                let depth = p.items[at].depth;
                let end = p.end(at);
                if back {
                    let over = (0..at).rev().find(|i| p.items[*i].depth <= depth);
                    if let Some(to) = over.filter(|i| p.items[*i].depth == depth) {
                        p.items[to..end].rotate_left(at - to);
                    }
                } else if p.items.get(end).is_some_and(|i| i.depth == depth) {
                    let to = p.end(end);
                    p.items[at..to].rotate_left(end - at);
                }
                p.edits = None;
            }
            Planning::Add(mark) => {
                let items = p.wanted(mark);
                let parent = p.parent;
                let session = session.to_owned();
                if !items.is_empty() {
                    let add = TodoChange::Add {
                        parent,
                        before: 0,
                        items,
                        session,
                    };
                    return self.change_todo(d, add);
                }
            }
            Planning::Leave => {
                let session = session.to_owned();
                let none = TodoChange::Add {
                    parent: p.parent,
                    before: 0,
                    items: Vec::new(),
                    session: session.clone(),
                };
                d.todo.plans.remove(&session);
                d.drops_plan(&session);
                return self.change_todo(d, none);
            }
        }
        Effect::none()
    }
}

fn tree_of(v: Value) -> Option<TodoTree> {
    v.is_object().then(|| serde_json::from_value(v).ok())?
}
