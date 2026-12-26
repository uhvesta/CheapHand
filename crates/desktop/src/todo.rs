//! The todo tree and the inbox: what of them is in view, and what is done with them. An item shows
//! beside its chat, so one is in view whenever the conversation in view is that of an item.

use std::collections::HashMap;
use std::time::Duration;

use cheaphand_protocol::{
    Attachment, Item, ItemChange, NewItem, Proposal, Proposed, Stage, Todo, Waiting, WhyKind,
};
use cheaphand_view::History;
use cheaphand_view::todo::{Mark, Row, TodoAsk, Tree, title_of};
use serde_json::Value;
use tca::Effect;

use crate::aside::{Offer, PageOf, Palette, Purpose};
use crate::desk::{Action, Desk, Desking, Talk};
use crate::subs::{Of, Sub, Turn};

/// How long after the last key the words of an item go to the server.
const WRITES: Duration = Duration::from_millis(400);

/// What stands in place of the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    Tree,
    Inbox,
}

/// What tells an entry of the inbox from the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    session: String,
    item: u64,
    kind: WhyKind,
    review: u64,
}

impl Key {
    pub fn of(w: &Waiting) -> Self {
        Self {
            session: w.session.clone(),
            item: w.item,
            kind: w.why.kind,
            review: w.review.as_ref().map_or(0, |r| r.id),
        }
    }
}

#[derive(Default)]
pub struct Plan {
    pub tree: Tree,
    /// Changes with everything here.
    pub rev: u64,
    pub sheet: Option<Sheet>,
    /// The entry of the inbox that is in view, and where in the list it stood.
    entry: Option<Key>,
    at: usize,
    /// Somebody picked it: where there is no room for both, it shows in place of the list.
    pub picked: bool,
    /// What the review that is open was opened from.
    pub reviews: Option<Waiting>,
    /// That review closes once the agent has the comments on it.
    leaves: bool,
    pub wants: Option<Wants>,
    /// What its user wrote and the server doesn't have yet.
    mine: Vec<Mine>,
    /// In a window without room for both, what the item says shows in place of its chat.
    pub over_chat: bool,
}

/// The title of an item, or what done means, as it is being written.
struct Mine {
    id: u64,
    outcome: bool,
    text: String,
    sent: bool,
}

/// What a planning chat proposed, as its user wants it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wants {
    pub of: u64,
    pub base: Proposal,
    pub all: Vec<Want>,
    /// The one whose words are being changed.
    pub edits: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub on: bool,
    pub title: String,
    pub outcome: String,
    pub under: Option<usize>,
    pub deep: usize,
}

impl Wants {
    fn new(of: u64, base: Proposal) -> Self {
        let mut all: Vec<Want> = Vec::new();
        for p in &base.items {
            let above = p.under.and_then(|u| all.get(u));
            all.push(Want {
                on: true,
                deep: above.map_or(0, |a| a.deep + 1),
                title: p.title.clone(),
                outcome: p.outcome.clone(),
                under: p.under.filter(|_| above.is_some()),
            });
        }
        Self {
            of,
            base,
            all,
            edits: None,
        }
    }

    /// Takes one along with all under it, or leaves those out.
    fn tick(&mut self, at: usize) {
        let Some(on) = self.all.get(at).map(|w| !w.on) else {
            return;
        };
        let mut family = vec![at];
        for (i, w) in self.all.iter_mut().enumerate().skip(at) {
            if i == at || w.under.is_some_and(|u| family.contains(&u)) {
                family.push(i);
                w.on = on;
            }
        }
    }

    pub fn count(&self) -> usize {
        self.all.iter().filter(|w| w.on).count()
    }

    /// What is left of it. One whose own is left out stands under the next above that.
    fn proposal(&self) -> Proposal {
        let mut places = vec![None; self.all.len()];
        let mut items = Vec::new();
        for (i, w) in self.all.iter().enumerate() {
            let above = w.under.and_then(|u| places[u]);
            if !w.on {
                places[i] = above;
                continue;
            }
            places[i] = Some(items.len());
            items.push(Proposed {
                title: w.title.clone(),
                outcome: w.outcome.clone(),
                under: above,
            });
        }
        Proposal {
            items,
            ..self.base.clone()
        }
    }
}

/// Where an item goes from where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    Up,
    Down,
    /// Under the one before it, or out from under its own.
    In,
    Out,
}

/// Something done with the tree or the inbox.
#[derive(Debug, Clone)]
pub enum Deed {
    Tree,
    Inbox,
    /// Unfolds the tree at the left, or folds it.
    Left,
    Got(Result<Value, String>),
    Ask(TodoAsk),
    Did {
        ask: Box<TodoAsk>,
        answer: Result<Value, String>,
    },
    /// Shows an item with its chat.
    Open(u64),
    /// Its other chat: the one it is planned in, or the one that works on it.
    Chat {
        planned: bool,
    },
    /// The words of the item in view, or its chat, where there is no room for both.
    Turn,
    /// Its title reads like this now, or what done means.
    Write {
        id: u64,
        outcome: bool,
        text: String,
    },
    Save,
    Start(u64),
    Run(bool),
    Choose(u64),
    Step {
        back: bool,
    },
    Fold {
        id: u64,
        folded: bool,
    },
    Shift(u64, Shift),
    /// All that can be done with an item, or only what fits these words.
    Menu(u64, &'static str),
    Attach(u64),
    /// Shows an entry of the inbox, or the list again.
    Entry(Option<Key>),
    Tick(usize),
    Edit(Option<usize>),
    Word {
        title: String,
        outcome: String,
    },
    /// Adds what is ticked of the proposal, or puts it away.
    Take {
        ready: bool,
    },
    Refuse,
    /// Opens the review of an entry, or the chat that the entry is from.
    Review(Box<Waiting>),
    Chatting(Box<Waiting>),
    /// Opens a review from the item that it is attached to.
    OpenReview {
        item: u64,
        review: Box<Attachment>,
    },
    /// The item in view isn't done, and its chat is to say why.
    Missing,
    /// The chat that plans the item in view is to fill it in from what was said there.
    Make,
    /// All that can be done with the item in view.
    More,
    /// Leaves the page that lies over the conversation.
    Leave,
    /// What its user thinks of the review that is open.
    Judge {
        done: bool,
    },
}

impl Plan {
    pub fn item(&self, id: u64) -> Option<&Item> {
        self.tree.todo.item(id)
    }

    /// The entry of the inbox that is in view, and its place.
    pub fn chosen(&self) -> Option<(usize, &Waiting)> {
        let all = &self.tree.todo.inbox;
        let of = |k: &Key| all.iter().position(|w| Key::of(w) == *k);
        let at = self.entry.as_ref().and_then(of);
        // Once one is dealt with, the next takes its place.
        let at = at.unwrap_or(self.at.min(all.len().saturating_sub(1)));
        Some((at, all.get(at)?))
    }

    /// The words that are being written win over what the server has.
    fn take(&mut self, todo: Todo, front: u64) {
        // What nobody looked at yet doesn't keep its place in view.
        let was = self.entry.as_ref().and_then(|_| self.chosen());
        let was = was.map(|c| (c.0, Key::of(c.1)));
        let (at, rows) = (self.tree.at, self.tree.rows());
        self.tree.take(todo);
        if at != 0 && self.tree.at == 0 {
            // The line that takes the place of the one that is gone is chosen.
            let place = rows.iter().position(|r| r.id == at).unwrap_or(0);
            let rows = self.tree.rows();
            let next = rows.get(place).or(rows.last());
            self.tree.at = next.map_or(0, |r| r.id);
        }
        self.mine
            .retain(|m| m.id == front || m.outcome || !m.text.trim().is_empty());
        for m in &self.mine {
            if let Some(i) = self.tree.todo.item_mut(m.id) {
                let to = if m.outcome {
                    &mut i.outcome
                } else {
                    &mut i.title
                };
                to.clone_from(&m.text);
            }
        }
        if let Some((at, key)) = was {
            self.at = at;
            let there = self.tree.todo.inbox.iter().any(|w| Key::of(w) == key);
            self.picked &= there;
            self.entry = there.then_some(key);
            self.look();
        }
    }

    /// The entry in view stays there, whatever else comes in.
    fn look(&mut self) {
        self.entry = self.chosen().map(|c| Key::of(c.1));
    }

    /// Keeps the proposal of the item in view, and what was done with it for as long as it is the
    /// same.
    fn mind_wants(&mut self, front: u64) {
        let now = self.item(front).and_then(|i| i.proposal.clone());
        let same = |w: &Wants| w.of == front && Some(&w.base) == now.as_ref();
        if !self.wants.as_ref().is_some_and(same) {
            self.wants = now.map(|p| Wants::new(front, p));
        }
    }
}

/// Whether the user is to say if it is done.
pub fn is_asked(i: &Item) -> bool {
    let kind = i.why.as_ref().map(|w| w.kind);
    i.stage == Stage::NeedsYou
        && matches!(
            kind,
            Some(WhyKind::SaysDone | WhyKind::AllDone | WhyKind::Review)
        )
}

/// The tree and the item in view, with what belongs to that.
pub(crate) type LinesOf = (u64, u64, Vec<Sub>);

/// A line of the todo tree at the left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Item {
        row: Row,
        /// It is in view.
        front: bool,
        /// What shows of it has a line of its own.
        inside: bool,
    },
    /// Something that belongs to the item over it.
    Sub(Sub),
}

impl Line {
    pub const fn is_front(&self) -> bool {
        match self {
            Self::Item { front, inside, .. } => *front && !*inside,
            Self::Sub(s) => s.front,
        }
    }

    /// What goes there.
    pub fn go(&self) -> Action {
        match self {
            // Its chat is in view already, under what shows of it.
            Self::Item { inside: true, .. } => Action::Alone,
            Self::Item { row, .. } => Action::Todo(Deed::Open(row.id)),
            Self::Sub(s) => s.go(),
        }
    }
}

impl Desk {
    /// What the lines at the left are made of, but for the rows: they are made again once it is
    /// different.
    pub(crate) fn lines_of(&self) -> LinesOf {
        let away = self.plan.sheet.is_some() || self.archive.is_some() || self.settings.is_some();
        let here = if away { 0 } else { self.item_in_view() };
        let subs = self.plan.item(here).map(|i| self.subs_of(i, true));
        (self.plan.rev, here, subs.unwrap_or_default())
    }

    /// The lines of the tree at the left, with what belongs to the items under them.
    pub(crate) fn todo_lines(&self, rows: &[Row], of: &LinesOf) -> Vec<Line> {
        let items = &self.plan.tree.todo.items;
        let worked = items.iter().filter(|i| !i.session.is_empty());
        let worked: HashMap<u64, &Item> = worked.map(|i| (i.id, i)).collect();
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let front = row.id == of.1;
            let subs = match worked.get(&row.id) {
                _ if front => of.2.clone(),
                Some(i) if row.open != Some(false) => self.subs_of(i, false),
                _ => Vec::new(),
            };
            let deep = row.deep;
            out.push(Line::Item {
                row: row.clone(),
                front,
                inside: subs.iter().any(|s| s.front),
            });
            out.extend(subs.into_iter().map(|s| {
                let depth = deep + s.depth;
                Line::Sub(Sub { depth, ..s })
            }));
        }
        out
    }

    /// What belongs to an item: all of it if that is in view, and else what is new to its user.
    fn subs_of(&self, i: &Item, front: bool) -> Vec<Sub> {
        if i.session.is_empty() {
            return Vec::new();
        }
        let c = &self.in_view().chat;
        if front && c.session == i.session {
            return self.subs(&i.session, &c.cwd, &[]);
        }
        let over = i.stage.is_over();
        let all = i
            .links
            .iter()
            .filter_map(|a| Some((a, a.review.as_deref()?)));
        all.filter(|(_, r)| !r.done && !over && (front || r.new))
            .map(|(a, r)| Sub {
                session: i.session.clone(),
                cwd: String::new(),
                of: Of::Review(a.id),
                title: a.name.clone(),
                turn: if r.told { Turn::Agent } else { Turn::You },
                new: r.new,
                depth: 1,
                front: false,
            })
            .collect()
    }

    /// The item whose chat is in view, or 0.
    pub fn item_in_view(&self) -> u64 {
        self.in_view().item
    }

    /// The entries of the inbox and the items, where there are any, and what makes one.
    pub(crate) fn todo_deeds(&self) -> Vec<(&'static str, &'static str, &'static str, Action)> {
        let plan = &self.plan;
        let mut out = vec![(
            "New todo item",
            "add task plan",
            "",
            Action::Todo(Deed::Ask(TodoAsk::Add(NewItem::default()))),
        )];
        if plan.tree.is_used() {
            out.push((
                "Todo",
                "items tasks plan",
                "Ctrl-Shift-T",
                Action::Todo(Deed::Tree),
            ));
        }
        if !plan.tree.todo.inbox.is_empty() {
            out.push((
                "Inbox",
                "waits questions reviews",
                "",
                Action::Todo(Deed::Inbox),
            ));
        }
        out
    }

    /// The items whose titles fit.
    pub(crate) fn item_finds(&self, want: &str) -> Vec<Offer> {
        let todo = &self.plan.tree.todo;
        let fits = |i: &&Item| title_of(i).to_lowercase().contains(want);
        let all = todo.items.iter().filter(fits).take(20);
        all.map(|i| {
            let mut above: Vec<_> = todo.above(i.id).into_iter().map(title_of).collect();
            above.push("Todo");
            above.reverse();
            Offer {
                label: title_of(i).to_owned(),
                hint: above.join(" / "),
                icon: "todo",
                group: None,
                go: vec![Action::Todo(Deed::Open(i.id))],
            }
        })
        .collect()
    }

    /// What can be done with an item, each with its key in the tree.
    pub(crate) fn item_offers(&self, id: u64) -> Vec<(&'static str, String, Action)> {
        let plan = &self.plan;
        let Some(i) = plan.item(id) else {
            return Vec::new();
        };
        let ask = |a| Action::Todo(Deed::Ask(a));
        let change = |change| ask(TodoAsk::Change { id, change });
        let kids = plan.tree.todo.family(id).len() - 1;
        let more = match kids {
            0 => String::new(),
            n => format!("and the {n} in it, "),
        };
        let mut out = vec![(
            "Open",
            "with its chat".to_owned(),
            Action::Todo(Deed::Open(id)),
        )];
        let mark = Mark::of(i);
        if matches!(mark, Mark::Working) {
            out.push((
                "Stop",
                "its chat and its steps stay".to_owned(),
                ask(TodoAsk::Stop { id }),
            ));
        }
        if is_asked(i) {
            out.push(("Yes, it's done", String::new(), change(ItemChange::Agree)));
        }
        if i.draft {
            let hint = if i.outcome.is_empty() {
                "once it says when it's done"
            } else {
                "an agent takes it when its turn comes"
            };
            let ready = ItemChange::Ready { under: false };
            out.push(("Ready", format!("{hint} (R)"), change(ready)));
        }
        if kids > 0 && !i.stage.is_over() && !i.outcome.is_empty() {
            let ready = ItemChange::Ready { under: true };
            let hint = "all that say when they are done".to_owned();
            out.push(("Ready, with all in it", hint, change(ready)));
        }
        if plan.tree.todo.may_start(id) {
            let hint = "only this one".to_owned();
            out.push(("Start now", hint, Action::Todo(Deed::Start(id))));
        }
        if !i.draft && !i.stage.is_over() {
            let hint = "no agent starts it, nor anything in it (D)".to_owned();
            out.push(("Draft", hint, change(ItemChange::Draft)));
        }
        let new = NewItem {
            parent: id,
            ..NewItem::default()
        };
        out.push((
            "Add under it",
            "a draft (N)".to_owned(),
            ask(TodoAsk::Add(new)),
        ));
        if i.stage.is_over() {
            let hint = "it isn't done after all".to_owned();
            out.push(("Open again", hint, change(ItemChange::Reopen)));
        } else {
            let hint = format!("{more}it stays in the tree (X)");
            out.push(("Drop", hint, change(ItemChange::Drop)));
        }
        let hint = format!("{more}for good");
        out.push(("Delete", hint, change(ItemChange::Delete)));
        out
    }

    /// Whether the review that is open waits for its user's word, and what there is to say.
    pub fn judged(&self) -> Option<bool> {
        let p = self.page.as_ref()?;
        if !matches!(p.of, PageOf::Review(_)) {
            return None;
        }
        match (&self.plan.reviews, self.item_in_view()) {
            (Some(w), 0) => Some(w.item != 0),
            (_, 0) => None,
            (w, id) => {
                let asked = self.plan.item(id).is_some_and(is_asked);
                (asked || w.is_some()).then_some(true)
            }
        }
    }
}

impl Desking {
    pub(crate) fn get_todo(&self) -> Effect<Action> {
        let (method, params) = TodoAsk::Get.request();
        let answer = self.call("", method, params);
        Effect::future(async move { Action::Todo(Deed::Got(answer.await)) })
            .cancellable("todo", true)
    }

    fn ask_todo(&self, ask: TodoAsk) -> Effect<Action> {
        let (method, params) = ask.request();
        let answer = self.call("", method, params);
        let ask = Box::new(ask);
        Effect::future(async move {
            Action::Todo(Deed::Did {
                ask,
                answer: answer.await,
            })
        })
    }

    pub(crate) fn with_todo(&self, d: &mut Desk, it: Deed) -> Effect<Action> {
        let front = d.item_in_view();
        d.plan.rev += 1;
        match it {
            Deed::Tree => d.lay(Sheet::Tree),
            Deed::Inbox => {
                d.plan.picked = false;
                d.lay(Sheet::Inbox);
            }
            Deed::Left => {
                d.drafts.tree = !d.drafts.tree;
                d.jotted = true;
            }
            Deed::Got(Ok(v)) => {
                if let Ok(todo) = serde_json::from_value(v) {
                    self.todo_is(d, todo);
                }
            }
            // A server that has no such thing.
            Deed::Got(Err(_)) => {}
            Deed::Ask(ask) => {
                // What was written before it comes before it.
                let words = self.save_words(d);
                return Effect::merge([words, self.ask_todo(ask)]);
            }
            Deed::Did { ask, answer } => return self.todo_did(d, *ask, answer),
            Deed::Open(id) => self.open_item(d, id, None),
            Deed::Chat { planned } => self.open_item(d, front, Some(planned)),
            Deed::Turn => d.plan.over_chat = !d.plan.over_chat,
            Deed::Write { id, outcome, text } => {
                d.plan.write(id, outcome, text);
                return Effect::future(async {
                    tokio::time::sleep(WRITES).await;
                    Action::Todo(Deed::Save)
                })
                .cancellable("todo words", true);
            }
            Deed::Save => return self.save_words(d),
            Deed::Start(id) => {
                let env = d.env().clone();
                return self.with_todo(d, Deed::Ask(TodoAsk::Start { id, env }));
            }
            Deed::Run(on) => {
                let env = d.env().clone();
                return self.with_todo(d, Deed::Ask(TodoAsk::Run { on, env }));
            }
            Deed::Choose(id) => d.plan.tree.choose(id),
            Deed::Step { back } => match d.plan.sheet {
                Some(Sheet::Inbox) => {
                    let at = d.plan.chosen().map_or(0, |c| c.0);
                    let to = if back {
                        at.checked_sub(1)
                    } else {
                        Some(at + 1)
                    };
                    let to = to.and_then(|at| d.plan.tree.todo.inbox.get(at));
                    if let Some(key) = to.map(Key::of) {
                        d.plan.entry = Some(key);
                    }
                }
                _ => d.plan.tree.step(back),
            },
            Deed::Fold { id, folded } => d.plan.tree.fold(id, folded),
            Deed::Shift(id, how) => {
                if let Some(change) = d.plan.shift(id, how) {
                    if let ItemChange::Move { parent, .. } = change {
                        d.plan.tree.fold(parent, false);
                    }
                    return self.with_todo(d, Deed::Ask(TodoAsk::Change { id, change }));
                }
            }
            Deed::Menu(id, text) => {
                d.palette = Some(Palette {
                    purpose: Purpose::Item,
                    of: cheaphand_protocol::item_name(id),
                    text: text.to_owned(),
                    at: 0,
                });
            }
            Deed::Attach(id) => {
                d.palette = Some(Palette {
                    purpose: Purpose::Attach,
                    of: cheaphand_protocol::item_name(id),
                    text: String::new(),
                    at: 0,
                });
            }
            Deed::Entry(key) => {
                d.plan.picked = key.is_some();
                if key.is_some() {
                    d.plan.entry = key;
                }
            }
            Deed::Tick(at) => {
                if let Some(w) = &mut d.plan.wants {
                    w.tick(at);
                }
            }
            Deed::Edit(at) => {
                if let Some(w) = &mut d.plan.wants {
                    w.edits = at.filter(|_| w.edits != at);
                }
            }
            Deed::Word { title, outcome } => {
                let w = d.plan.wants.as_mut();
                let one = w.and_then(|w| w.edits.and_then(|at| w.all.get_mut(at)));
                if let Some(one) = one {
                    (one.title, one.outcome) = (title, outcome);
                }
            }
            Deed::Take { ready } => {
                if let Some(w) = &d.plan.wants {
                    let proposal = w.proposal();
                    let (id, change) = (w.of, ItemChange::Accept { proposal, ready });
                    return self.with_todo(d, Deed::Ask(TodoAsk::Change { id, change }));
                }
            }
            Deed::Refuse => {
                let (id, change) = (front, ItemChange::Refuse);
                return self.with_todo(d, Deed::Ask(TodoAsk::Change { id, change }));
            }
            Deed::Review(w) => return self.open_review(d, *w),
            Deed::Chatting(w) if w.item != 0 => self.open_item(d, w.item, Some(false)),
            Deed::Chatting(w) => {
                let cwd = d.entry_of(&w.session).map(|s| s.cwd.clone());
                self.go(d, &w.session, &cwd.unwrap_or_default());
            }
            Deed::OpenReview { item, review } => {
                self.open_item(d, item, Some(false));
                return self.show_review(d, &review);
            }
            Deed::Missing => {
                d.plan.over_chat = false;
                d.in_view_mut().chat.flash("Say what is missing.");
            }
            Deed::Make => d.in_view_mut().chat.write_intent(""),
            Deed::More => return self.with_todo(d, Deed::Menu(front, "")),
            Deed::Leave => {
                d.plan.sheet = None;
                d.look();
            }
            Deed::Judge { done } => return self.judge(d, done),
        }
        Effect::none()
    }

    fn todo_is(&self, d: &mut Desk, todo: Todo) {
        let front = d.item_in_view();
        let worked = |d: &Desk| d.plan.item(front).is_some_and(|i| !i.session.is_empty());
        let had = worked(d);
        d.plan.take(todo, front);
        d.plan.mind_wants(front);
        // Its agent began: what it does shows, unless something is being said in the other chat.
        let t = d.in_view();
        let idle = !t.chat.busy && t.chat.draft().is_empty();
        if t.planned && idle && d.plan.sheet.is_none() && !had && worked(d) {
            self.open_item(d, front, Some(false));
        }
        let gone = |t: &&Talk| t.item != 0 && d.plan.item(t.item).is_none();
        let gone: Vec<_> = d.talks.iter().filter(gone).map(|t| t.id).collect();
        for id in gone {
            let sheet = d.plan.sheet;
            let shows = d.front == id;
            self.shut(d, id);
            if shows {
                d.plan.sheet = sheet.or(d.plan.tree.is_used().then_some(Sheet::Tree));
            }
        }
    }

    fn todo_did(
        &self,
        d: &mut Desk,
        ask: TodoAsk,
        answer: Result<Value, String>,
    ) -> Effect<Action> {
        if let TodoAsk::Change { id, change } = &ask {
            let (outcome, text) = match change {
                ItemChange::Title { text } => (false, Some(text)),
                ItemChange::Outcome { text } => (true, Some(text)),
                _ => (false, None),
            };
            let own = |m: &Mine| m.id == *id && m.outcome == outcome && Some(&m.text) == text;
            d.plan.mine.retain(|m| !own(m));
        }
        match (ask, answer) {
            (_, Err(why)) => d.in_view_mut().chat.flash(why),
            (TodoAsk::Add(n), Ok(v)) => {
                if let Some(id) = v["id"].as_u64() {
                    if d.plan.item(id).is_none() {
                        d.plan.tree.todo.items.push(Item {
                            id,
                            title: n.title,
                            outcome: n.outcome,
                            parent: n.parent,
                            draft: true,
                            ..Item::default()
                        });
                    }
                    self.open_item(d, id, None);
                }
            }
            _ => {}
        }
        self.get_todo()
    }

    fn save_words(&self, d: &mut Desk) -> Effect<Action> {
        let mut out = Vec::new();
        for m in &mut d.plan.mine {
            if m.sent || !m.outcome && m.text.trim().is_empty() {
                continue;
            }
            m.sent = true;
            let text = m.text.clone();
            let change = if m.outcome {
                ItemChange::Outcome { text }
            } else {
                ItemChange::Title { text }
            };
            out.push(self.ask_todo(TodoAsk::Change { id: m.id, change }));
        }
        Effect::merge(out)
    }

    /// Shows an item with the chat that it is planned in, or the one that works on it.
    pub(crate) fn open_item(&self, d: &mut Desk, id: u64, planned: Option<bool>) {
        let begun = |i: &Item| !i.draft && !i.session.is_empty();
        let planned = planned.unwrap_or_else(|| !d.plan.item(id).is_some_and(begun));
        d.plan.tree.choose(id);
        let is = |t: &&Talk| t.item == id && t.planned == planned;
        let talk = d.talks.iter().find(is).map(|t| t.id);
        let talk = talk.unwrap_or_else(|| {
            let talk = d.make("", "");
            if let Some(t) = d.talk_mut(talk) {
                t.chat = t.chat.of_item(id, planned);
                t.chat.keys_help = crate::keys::help();
                t.chat.history = History::new(self.world.desktop.said(""));
                (t.item, t.planned) = (id, planned);
            }
            talk
        });
        d.show(talk);
        d.plan.over_chat = false;
        d.plan.mind_wants(id);
        self.let_go(d);
    }

    fn open_review(&self, d: &mut Desk, w: Waiting) -> Effect<Action> {
        let Some(a) = w.review.clone() else {
            return Effect::none();
        };
        if w.item == 0 {
            let cwd = d.entry_of(&w.session).map(|s| s.cwd.clone());
            self.go(d, &w.session, &cwd.unwrap_or_default());
        } else {
            self.open_item(d, w.item, Some(false));
        }
        d.plan.reviews = Some(w);
        self.show_review(d, &a)
    }

    /// The review that is open is done, or it isn't, and its comments say why.
    fn judge(&self, d: &mut Desk, done: bool) -> Effect<Action> {
        let id = d.item_in_view();
        let from = d.plan.reviews.clone();
        if !done && d.in_view().unsent() > 0 {
            // It stays open until they are sent, since it says why they weren't.
            d.plan.leaves = true;
            return self.act(d, Action::SendNotes);
        }
        let open =
            |t: &cheaphand_protocol::Thread| t.stands != cheaphand_protocol::Stands::Resolved;
        let told = d.in_view().chat.notes.iter().any(open);
        let ask = match (id, from) {
            (0, Some(w)) => TodoAsk::Dealt {
                session: w.session,
                review: w.review.map_or(0, |r| r.id),
            },
            (0, None) => return Effect::none(),
            _ if done => TodoAsk::Change {
                id,
                change: ItemChange::Agree,
            },
            _ if told => TodoAsk::Change {
                id,
                change: ItemChange::NotYet {
                    text: "See the comments on the review.".to_owned(),
                },
            },
            _ => {
                d.turn_to(None);
                let c = &mut d.in_view_mut().chat;
                c.flash("Say what is missing.");
                return Effect::none();
            }
        };
        self.close_page(d);
        self.with_todo(d, Deed::Ask(ask))
    }

    /// Closes the page, and shows again what it was opened from.
    pub(crate) fn close_page(&self, d: &mut Desk) {
        d.turn_to(None);
        d.plan.leaves = false;
        if d.plan.reviews.take().is_some() {
            d.lay(Sheet::Inbox);
        }
    }

    /// The comments of the review that is open are with the agent, or `failed` to get there.
    pub(crate) fn comments_went(&self, d: &mut Desk, failed: bool) {
        if std::mem::take(&mut d.plan.leaves) && !failed {
            self.close_page(d);
        }
    }
}

impl Desk {
    /// Shows one of the two in place of the conversation.
    fn lay(&mut self, sheet: Sheet) {
        self.turn_to(None);
        (self.archive, self.settings) = (None, None);
        self.plan.reviews = None;
        self.plan.sheet = Some(sheet);
        if sheet == Sheet::Inbox {
            self.plan.look();
        }
    }
}

impl Plan {
    fn write(&mut self, id: u64, outcome: bool, text: String) {
        let Some(i) = self.tree.todo.item_mut(id) else {
            return;
        };
        let to = if outcome {
            &mut i.outcome
        } else {
            &mut i.title
        };
        to.clone_from(&text);
        self.mine.retain(|m| m.id != id || m.outcome != outcome);
        self.mine.push(Mine {
            id,
            outcome,
            text,
            sent: false,
        });
    }

    /// The change that takes an item there, if there is such a place.
    fn shift(&self, id: u64, how: Shift) -> Option<ItemChange> {
        let todo = &self.tree.todo;
        let parent = todo.item(id)?.parent;
        let beside: Vec<u64> = todo.under(parent).map(|i| i.id).collect();
        let at = beside.iter().position(|i| *i == id)?;
        let to = |parent, before: Option<&u64>| ItemChange::Move {
            parent,
            before: before.copied().unwrap_or(0),
        };
        Some(match how {
            Shift::Up => to(parent, Some(beside.get(at.checked_sub(1)?)?)),
            Shift::Down => {
                beside.get(at + 1)?;
                to(parent, beside.get(at + 2))
            }
            Shift::In => to(*beside.get(at.checked_sub(1)?)?, None),
            Shift::Out => {
                let up = todo.item(parent)?.parent;
                let beside: Vec<u64> = todo.under(up).map(|i| i.id).collect();
                let at = beside.iter().position(|i| *i == parent)?;
                to(up, beside.get(at + 1))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposed(title: &str, under: Option<usize>) -> Proposed {
        Proposed {
            title: title.into(),
            under,
            ..Proposed::default()
        }
    }

    #[test]
    fn what_is_left_out_leaves_nothing_hanging() {
        let base = Proposal {
            items: vec![
                proposed("orders", None),
                proposed("list", Some(0)),
                proposed("again", Some(0)),
                proposed("addresses", None),
            ],
            ..Proposal::default()
        };
        let mut w = Wants::new(1, base);
        w.tick(0);
        assert_eq!(w.count(), 1, "what is in it goes along");
        w.tick(2);
        let left = |w: &Wants| {
            let all = w.proposal().items.into_iter();
            all.map(|p| (p.title, p.under)).collect::<Vec<_>>()
        };
        let one = |t: &str, u| (t.to_owned(), u);
        assert_eq!(left(&w), [one("again", None), one("addresses", None)]);
        w.tick(0);
        assert_eq!(left(&w)[2], one("again", Some(0)));
    }

    #[test]
    fn an_item_goes_up_down_in_and_out() {
        let mut p = Plan::default();
        for (title, parent) in [("a", 0), ("b", 0), ("c", 2), ("d", 0)] {
            let n = NewItem {
                title: title.into(),
                parent,
                ..NewItem::default()
            };
            p.tree.todo.add(n, 1).unwrap();
        }
        let to = |id, how| match p.shift(id, how) {
            Some(ItemChange::Move { parent, before }) => Some((parent, before)),
            _ => None,
        };
        assert_eq!(to(2, Shift::Up), Some((0, 1)));
        assert_eq!(to(1, Shift::Up), None);
        assert_eq!(to(1, Shift::Down), Some((0, 4)));
        assert_eq!(to(2, Shift::Down), Some((0, 0)));
        assert_eq!(to(4, Shift::Down), None);
        assert_eq!(to(4, Shift::In), Some((2, 0)));
        assert_eq!(to(3, Shift::Out), Some((0, 4)));
        assert_eq!(to(1, Shift::Out), None);
    }

    #[test]
    fn words_that_are_being_written_stay() {
        let mut p = Plan::default();
        let id = p.tree.todo.add(NewItem::default(), 1).unwrap();
        let server = p.tree.todo.clone();
        p.write(id, false, "Coupons".into());
        p.write(id, true, "They work".into());
        p.take(server.clone(), id);
        assert_eq!(p.item(id).unwrap().title, "Coupons");
        p.mine.clear();
        p.take(server, id);
        assert_eq!(p.item(id).unwrap().title, "");
    }

    #[test]
    fn the_entry_that_was_looked_at_stays_in_view() {
        let waits = |all: &[&str]| Todo {
            inbox: (all.iter())
                .map(|s| Waiting {
                    session: (*s).to_owned(),
                    ..Waiting::default()
                })
                .collect(),
            ..Todo::default()
        };
        let mut p = Plan::default();
        let at = |p: &Plan| p.chosen().unwrap().1.session.clone();
        p.take(waits(&["a"]), 0);
        p.take(waits(&["b", "a"]), 0);
        assert_eq!(at(&p), "b", "nobody saw the first one");
        p.look();
        p.take(waits(&["c", "b", "a"]), 0);
        assert_eq!(at(&p), "b");
        // The one after it takes its place, and stays in turn.
        p.take(waits(&["c", "a"]), 0);
        assert_eq!(at(&p), "a");
        p.take(waits(&["d", "c", "a"]), 0);
        assert_eq!(at(&p), "a");
    }
}
