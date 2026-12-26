//! The todo tree and the inbox, which take the whole window while they are open. The conversation
//! goes on behind them.

use std::collections::BTreeMap;

use cheaphand_protocol::{
    Attachment, Event, Happened, Item, ItemChange, NewItem, Stage, Todo, Waiting, Why, WhyKind,
};
use cheaphand_view::todo::{Picks, TodoAsk, Tree, title_of};
use cheaphand_view::{Ask, Chat, Effect};
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};
use serde_json::Value;

use crate::keys::Act;
use crate::screen::Screen;
use crate::theme::Theme;

mod entry;
mod foot;
mod inbox;
mod item;
mod page;
mod rows;
#[cfg(test)]
mod tests;

use entry::{Entry, Of};
pub(crate) use inbox::wait_line;
use page::Hit;

/// How long a word about what was done stays, in milliseconds.
const SAYS: u64 = 5000;

/// What is in view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum View {
    /// The conversation.
    #[default]
    Shut,
    Tree,
    Item(u64),
    Inbox,
    /// A chat that something in the inbox comes from.
    Chat,
}

/// Whose question to the server it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum To {
    Todo(TodoAsk),
    /// That of a chat in here, by its number.
    Talk(u64, Ask),
}

/// What is left to do for the program around this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wish {
    Ask(To),
    Copy(String),
}

/// A chat that is wanted, which begins like the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Wanted {
    Item(u64, bool),
    Session(String, Option<Attachment>),
}

/// The chat of what is in view.
struct Talk {
    /// Answers to an earlier one are told from its own by it.
    number: u64,
    /// The item is planned in it, and not worked on.
    planned: bool,
    screen: Screen,
    /// A review to show once the session is there.
    review: Option<Attachment>,
}

pub(crate) struct Planner {
    pub tree: Tree,
    view: View,
    /// Where Esc goes from an item or a chat.
    back: View,
    talk: Option<Talk>,
    wanted: Option<Wanted>,
    talks: u64,
    /// The keys go to the chat, and not to what stands beside it.
    at_chat: bool,
    /// Its chat is the one for planning because the user asked for that one.
    plans: bool,
    /// What is being typed outside a chat.
    entry: Option<Entry>,
    /// The proposal in view, and the line of it that is chosen.
    picks: Option<Picks>,
    pick_at: usize,
    /// Which line of the inbox is chosen.
    at: usize,
    /// The next `x` does it.
    sure: Option<u64>,
    /// All keys show.
    all_keys: bool,
    /// Ctrl-X was pressed, and the next key says what for.
    begun: bool,
    says: Option<(String, u64)>,
    /// The first line in view, and whether the chosen one has to be.
    from: usize,
    follow: bool,
    /// The same for the text beside a chat, or under the inbox.
    down: usize,
    hits: Vec<Hit>,
    /// Where the chat was drawn.
    chat_area: Rect,
    /// The tree is asked for, and it changed since.
    asked: bool,
    stale: bool,
    out: Vec<Wish>,
    env: BTreeMap<String, String>,
    pub now: u64,
}

impl Planner {
    /// `env` is what the sessions get that it starts.
    pub fn new(env: BTreeMap<String, String>) -> Self {
        let mut p = Self {
            tree: Tree::default(),
            view: View::Shut,
            back: View::Tree,
            talk: None,
            wanted: None,
            talks: 0,
            at_chat: false,
            plans: false,
            entry: None,
            picks: None,
            pick_at: 0,
            at: 0,
            sure: None,
            all_keys: false,
            begun: false,
            says: None,
            from: 0,
            follow: true,
            down: 0,
            hits: Vec::new(),
            chat_area: Rect::ZERO,
            asked: false,
            stale: false,
            out: Vec::new(),
            env,
            now: 0,
        };
        p.get();
        p
    }

    pub fn is_open(&self) -> bool {
        self.view != View::Shut
    }

    /// How many things wait for the user.
    pub fn waiting(&self) -> usize {
        self.tree.todo.inbox.len()
    }

    /// The chat that the keys go to.
    pub fn front(&mut self) -> Option<&mut Screen> {
        let talks = self.at_chat && matches!(self.view, View::Item(_) | View::Chat);
        self.talk.as_mut().filter(|_| talks).map(|t| &mut t.screen)
    }

    /// Whether something in view changes by itself.
    pub fn is_moving(&self) -> bool {
        let talks = self.talk.as_ref().map(|t| &t.screen.chat);
        let moves = |c: &Chat| {
            let starts = !c.ready && !c.ended && !c.session.is_empty();
            c.busy || c.compacting || starts || c.flashed().is_some() || c.warned()
        };
        self.is_open() && (talks.is_some_and(moves) || self.saying().is_some())
    }

    pub fn set_now(&mut self, now: u64) {
        self.now = now;
        if let Some(t) = &mut self.talk {
            t.screen.chat.now = now;
        }
    }

    pub fn recolor(&mut self, theme: &Theme) {
        if let Some(t) = &mut self.talk {
            t.screen.theme = *theme;
        }
    }

    // ------------------------------------------------------------ opening and going back

    /// `/todo`, and with a title a new item.
    pub fn open(&mut self, title: &str) {
        self.show(View::Tree);
        self.get();
        if !title.trim().is_empty() {
            self.add(title, 0, 0);
        }
    }

    pub fn open_inbox(&mut self) {
        self.show(View::Inbox);
        self.at = 0;
        self.get();
    }

    fn show(&mut self, view: View) {
        self.drop_talk();
        self.view = view;
        self.entry = None;
        self.sure = None;
        self.down = 0;
        self.follow = true;
        self.from = 0;
        if view == View::Tree && self.tree.at == 0 {
            self.tree.step(false);
        }
    }

    fn open_item(&mut self, id: u64, plans: bool) {
        let Some(i) = self.tree.todo.item(id) else {
            return;
        };
        let planned = plans || is_planned(i);
        self.back = if self.view == View::Inbox {
            View::Inbox
        } else {
            View::Tree
        };
        self.show(View::Item(id));
        self.tree.choose(id);
        self.plans = plans;
        self.at_chat = true;
        self.wanted = Some(Wanted::Item(id, planned));
        self.mind_proposal();
    }

    /// Goes back to where this was opened from.
    fn go_back(&mut self) {
        match self.view {
            View::Item(_) | View::Chat => self.show(self.back),
            _ => self.show(View::Shut),
        }
    }

    /// The session goes on without anybody who watches.
    fn drop_talk(&mut self) {
        self.wanted = None;
        self.at_chat = false;
        if let Some(t) = self.talk.take()
            && !t.screen.chat.session.is_empty()
        {
            let leave = Ask::Leave(t.screen.chat.session.clone());
            self.out.push(Wish::Ask(To::Talk(t.number, leave)));
        }
    }

    /// Begins the chat that is wanted. `main` is the conversation, which has the folder and the
    /// settings; what waits there is shown there.
    fn begin(&mut self, main: &mut Screen) {
        let Some(w) = self.wanted.take() else { return };
        let (chat, planned, review) = match w {
            Wanted::Item(id, planned) => (main.chat.of_item(id, planned), planned, None),
            Wanted::Session(s, review) if s == main.chat.session => {
                if let Some(of) = review {
                    main.chat.read_sent(of);
                }
                return self.show(View::Shut);
            }
            Wanted::Session(s, review) => (main.chat.of_session(&s), false, review),
        };
        self.talks += 1;
        let mut screen = Screen::new(chat, main.theme);
        screen.hint = if planned {
            "Ask, or say what you're after"
        } else {
            "Steer it"
        };
        self.talk = Some(Talk {
            number: self.talks,
            planned,
            screen,
            review,
        });
    }

    // ------------------------------------------------------------ what the server tells

    /// Asks for all of it, once at a time.
    fn get(&mut self) {
        if self.asked {
            self.stale = true;
            return;
        }
        self.asked = true;
        self.ask(TodoAsk::Get);
    }

    fn ask(&mut self, a: TodoAsk) {
        self.out.push(Wish::Ask(To::Todo(a)));
    }

    /// Whether what happened is only for this.
    pub fn happened(&mut self, session: &str, h: &Happened) -> bool {
        if h.event == Event::Todo {
            self.get();
            return true;
        }
        if let Some(t) = &mut self.talk
            && !matches!(h.event, Event::Writing { .. } | Event::Wrote { .. })
        {
            t.screen.chat.happened(session, h.clone());
        }
        false
    }

    pub fn answered(&mut self, to: To, answer: Result<Value, String>) {
        match to {
            To::Todo(a) => self.told(&a, answer),
            To::Talk(n, a) => match &mut self.talk {
                Some(t) if t.number == n => t.screen.chat.answered(a, answer),
                // It was left before it was there.
                _ => {
                    if let (Ask::Open(_), Ok(v)) = (&a, &answer)
                        && let Some(s) = v["session"].as_str()
                    {
                        let leave = Ask::Leave(s.to_owned());
                        self.out.push(Wish::Ask(To::Talk(n, leave)));
                    }
                }
            },
        }
    }

    fn told(&mut self, a: &TodoAsk, answer: Result<Value, String>) {
        if *a == TodoAsk::Get {
            self.asked = false;
            if std::mem::take(&mut self.stale) {
                self.get();
            }
        }
        match (a, answer) {
            (TodoAsk::Get, Ok(v)) => {
                if let Ok(t) = serde_json::from_value(v) {
                    self.take(t);
                }
            }
            (TodoAsk::Add(_), Ok(v)) => {
                // The tree with the new one in it is on its way, and it can be opened without.
                let id = v["id"].as_u64().unwrap_or(0);
                if self.view == View::Tree && self.entry.is_none() {
                    self.tree.at = id;
                    self.follow = true;
                    self.wanted = Some(Wanted::Item(id, true));
                    self.view = View::Item(id);
                    self.back = View::Tree;
                    self.at_chat = true;
                    self.down = 0;
                }
                self.get();
            }
            (_, Ok(_)) => {}
            (_, Err(why)) => {
                self.say(why);
                // What was shown as done at once wasn't.
                if *a != TodoAsk::Get {
                    self.get();
                }
            }
        }
    }

    fn take(&mut self, todo: Todo) {
        let waits = self.waits().map(|w| (w.session.clone(), w.why.id.clone()));
        let at = self.tree.at;
        self.tree.take(todo);
        if self.tree.at == 0 && at != 0 && self.view == View::Tree {
            self.tree.step(false);
        }
        // The same line of the inbox stays chosen.
        let inbox = &self.tree.todo.inbox;
        let same = inbox
            .iter()
            .position(|w| Some((&w.session, &w.why.id)) == waits.as_ref().map(|w| (&w.0, &w.1)));
        self.at = same.unwrap_or(self.at).min(inbox.len().saturating_sub(1));
        if let View::Item(id) = self.view {
            match self.tree.todo.item(id) {
                Some(i) => {
                    let planned = self.plans || is_planned(i);
                    self.tree.choose(id);
                    self.mind_chat(id, planned);
                }
                None if self.tree.todo.last >= id => {
                    self.go_back();
                    self.say("It is gone.");
                }
                None => {}
            }
        }
        self.mind_proposal();
    }

    /// Once an agent works on the item in view, its chat is the one to see, unless something was
    /// typed for the other.
    fn mind_chat(&mut self, id: u64, planned: bool) {
        let Some(t) = &self.talk else { return };
        let idle = t.screen.editor.is_empty() && !t.screen.chat.busy;
        if t.planned != planned && idle {
            let at_chat = self.at_chat;
            self.drop_talk();
            self.at_chat = at_chat;
            self.wanted = Some(Wanted::Item(id, planned));
        }
    }

    /// Takes in what the planning chat of the item in view proposes. A new one has the keys, unless
    /// something is being typed.
    fn mind_proposal(&mut self) {
        let of = match self.view {
            View::Item(id) => self.tree.todo.item(id).and_then(|i| i.proposal.as_ref()),
            _ => None,
        };
        let Some(of) = of.filter(|p| !p.is_empty()) else {
            self.picks = None;
            return;
        };
        if self.picks.as_ref().is_some_and(|p| p.of == *of) {
            return;
        }
        self.picks = Some(Picks::new(of));
        self.pick_at = 0;
        self.down = 0;
        let types = self.talk.as_ref();
        if self.entry.is_none() && types.is_none_or(|t| t.screen.editor.is_empty()) {
            self.at_chat = false;
        }
    }

    /// The connection is another one.
    pub fn renew(&mut self) {
        self.out.retain(|w| matches!(w, Wish::Copy(_)));
        self.asked = false;
        self.stale = false;
        if let Some(t) = &mut self.talk {
            t.screen.chat.lost();
            t.screen.chat.reconnect();
        }
        self.get();
    }

    /// What is left to do for the program around this.
    pub fn wishes(&mut self, main: &mut Screen) -> Vec<Wish> {
        self.begin(main);
        self.do_effects();
        if let Some(t) = &mut self.talk
            && t.screen.chat.ready
            && let Some(of) = t.review.take()
        {
            t.screen.chat.read_sent(of);
        }
        self.do_effects();
        std::mem::take(&mut self.out)
    }

    /// Does what the chat wants done.
    fn do_effects(&mut self) {
        let Some(t) = &mut self.talk else { return };
        let number = t.number;
        for e in t.screen.effects() {
            let Some(t) = &mut self.talk else { return };
            let c = &mut t.screen.chat;
            match e {
                // Work goes on where nobody watches it.
                Effect::Ask(Ask::Close(s)) => {
                    self.out.push(Wish::Ask(To::Talk(number, Ask::Leave(s))));
                }
                Effect::Ask(a) => self.out.push(Wish::Ask(To::Talk(number, a))),
                Effect::Copy(text) => self.out.push(Wish::Copy(text)),
                Effect::Review(id) => c.read_review(id),
                Effect::PullChanges => c.read_pull(),
                Effect::Agent { call, .. } => c.go_to_call(&call),
                Effect::Leave(_) => self.go_back(),
                Effect::Todo(title) => self.open(&title),
                Effect::Inbox => self.open_inbox(),
                Effect::Beside(_)
                | Effect::Elsewhere { .. }
                | Effect::Machine(_)
                | Effect::Carry(_)
                | Effect::Pull(_)
                | Effect::KindPrompt(_)
                | Effect::Pair => c.flash("That is for your conversation. Esc goes back to it."),
                Effect::Notify(_) | Effect::Remember(_) | Effect::Draft(_) | Effect::Put { .. } => {
                }
            }
        }
    }

    // ------------------------------------------------------------ what can be done

    pub fn say(&mut self, what: impl Into<String>) {
        self.says = Some((what.into(), self.now + SAYS));
    }

    fn saying(&self) -> Option<&str> {
        let s = self.says.as_ref().filter(|s| self.now < s.1);
        s.map(|s| s.0.as_str())
    }

    /// Makes a change that shows at once. The server has the last word.
    fn change(&mut self, id: u64, change: ItemChange) {
        let now = self.now;
        if let Err(why) = self.tree.todo.change(id, change.clone(), now) {
            return self.say(why);
        }
        self.follow = true;
        self.ask(TodoAsk::Change { id, change });
    }

    fn add(&mut self, title: &str, parent: u64, before: u64) {
        self.ask(TodoAsk::Add(NewItem {
            title: title.trim().to_owned(),
            parent,
            before,
            ..NewItem::default()
        }));
    }

    /// The item that keys are about, outside the chat.
    fn chosen(&self) -> Option<&Item> {
        let id = match self.view {
            View::Tree => self.tree.at,
            View::Item(id) => id,
            View::Inbox => self.waits()?.item,
            View::Shut | View::Chat => return None,
        };
        self.tree.todo.item(id)
    }

    /// The chosen line of the inbox.
    fn waits(&self) -> Option<&Waiting> {
        self.tree.todo.inbox.get(self.at)
    }

    /// What the chosen line waits for its user with, and the session that asks.
    fn why(&self) -> Option<(&Why, &str)> {
        if self.view == View::Inbox {
            return self.waits().map(|w| (&w.why, w.session.as_str()));
        }
        let i = self.chosen().filter(|i| i.stage == Stage::NeedsYou)?;
        Some((i.why.as_ref()?, i.session.as_str()))
    }

    /// Answers the question in view with one of what there is to choose.
    fn answer(&mut self, nth: usize) {
        let Some((why, session)) = self.why() else {
            return;
        };
        let (session, question) = (session.to_owned(), why.id.clone());
        let a = match (why.kind, why.choices.get(nth)) {
            (WhyKind::Question, Some(c)) => TodoAsk::Reply {
                session,
                question,
                text: c.label.clone(),
            },
            (WhyKind::Question, None) if nth == why.choices.len() => {
                self.entry = Some(Entry::new(Of::Answer { session, question }, ""));
                return;
            }
            (WhyKind::Permission, _) if nth < 2 => TodoAsk::Allow {
                session,
                question,
                yes: nth == 0,
            },
            _ => return,
        };
        self.answer_with(a);
    }

    /// Sends an answer, after which that question waits no more.
    fn answer_with(&mut self, a: TodoAsk) {
        if let TodoAsk::Reply { question, .. } | TodoAsk::Allow { question, .. } = &a {
            let t = &mut self.tree.todo;
            t.inbox.retain(|w| w.why.id != *question);
            for i in &mut t.items {
                if i.why.as_ref().is_some_and(|w| w.id == *question) {
                    (i.stage, i.why) = (Stage::Working, None);
                }
            }
        }
        self.ask(a);
        self.at = self.at.min(self.waiting().saturating_sub(1));
    }

    /// The user is through with the chosen line: it is done, or was seen.
    fn agree(&mut self) {
        if let Some(id) = self.chosen().map(|i| i.id) {
            self.tree.todo.inbox.retain(|w| w.item != id);
            self.change(id, ItemChange::Agree);
        } else if let Some(w) = self.waits().filter(|_| self.view == View::Inbox).cloned() {
            let session = w.session;
            self.ask(match &w.review {
                Some(r) => TodoAsk::Dealt {
                    session,
                    review: r.id,
                },
                None => TodoAsk::Seen { session },
            });
            self.tree.todo.inbox.remove(self.at);
        }
        self.at = self.at.min(self.waiting().saturating_sub(1));
    }

    /// Opens what the chosen line of the inbox is about: the review if there is one and it is
    /// `reads`, and else the chat.
    fn open_waiting(&mut self, reads: bool) {
        let Some(w) = self.waits().cloned() else {
            return;
        };
        // One that only holds others has no agent of its own.
        if w.item != 0 && w.session.is_empty() {
            return self.open_item(w.item, false);
        }
        self.back = View::Inbox;
        self.show(match w.item {
            0 => View::Chat,
            id => View::Item(id),
        });
        self.at_chat = true;
        let review = w.review.filter(|_| reads);
        self.wanted = Some(Wanted::Session(w.session, review));
    }

    /// Drops an item, or takes one that is over away for good. That is asked once where something
    /// would be lost.
    fn drop_item(&mut self, sure: bool) {
        let Some(i) = self.chosen() else { return };
        let (id, over) = (i.id, i.stage.is_over());
        let t = &self.tree.todo;
        let works = |i: &u64| t.item(*i).is_some_and(|i| i.stage == Stage::Working);
        let works = t.family(id).iter().any(works);
        if (over || works) && !sure {
            self.sure = Some(id);
            return self.say(if over {
                "It goes for good, with all in it. x again does it."
            } else {
                "An agent is at work on it. x again drops it."
            });
        }
        self.says = None;
        self.change(
            id,
            if over {
                ItemChange::Delete
            } else {
                ItemChange::Drop
            },
        );
        if self.view == View::Tree && self.tree.todo.item(self.tree.at).is_none() {
            self.tree.at = 0;
            self.tree.step(false);
        }
    }

    /// Moves the chosen item among the others.
    fn shift(&mut self, to: KeyCode) {
        let Some(i) = self.chosen() else { return };
        let (id, parent) = (i.id, i.parent);
        let t = &self.tree.todo;
        let all: Vec<u64> = t.under(parent).map(|i| i.id).collect();
        let at = all.iter().position(|a| *a == id).unwrap_or(0);
        let after = |id: u64| {
            let above = t.item(id).map_or(0, |i| i.parent);
            let mut next = t.under(above).skip_while(|i| i.id != id).skip(1);
            next.next().map_or(0, |i| i.id)
        };
        let to = match to {
            KeyCode::Up if at > 0 => (parent, all[at - 1]),
            KeyCode::Down if at + 1 < all.len() => (parent, after(all[at + 1])),
            KeyCode::Right if at > 0 => (all[at - 1], 0),
            KeyCode::Left if parent != 0 => (t.item(parent).map_or(0, |i| i.parent), after(parent)),
            _ => return,
        };
        let (parent, before) = to;
        self.change(id, ItemChange::Move { parent, before });
        self.tree.choose(id);
    }

    fn ready(&mut self, under: bool) {
        let Some(i) = self.chosen() else { return };
        let id = i.id;
        if i.stage.is_over() {
            self.change(id, ItemChange::Reopen);
        } else if i.outcome.is_empty() {
            self.entry = Some(Entry::new(Of::Outcome { id, ready: true }, ""));
        } else {
            self.change(id, ItemChange::Ready { under });
        }
    }

    fn run(&mut self) {
        let on = !self.tree.todo.run;
        self.tree.todo.run = on;
        self.tree.todo.paused.clear();
        let env = self.env.clone();
        self.ask(TodoAsk::Run { on, env });
    }

    fn at_once(&mut self, more: bool) {
        let n = self.tree.todo.at_once;
        let n = if more { n + 1 } else { n.max(2) - 1 };
        self.tree.todo.at_once = n;
        self.ask(TodoAsk::AtOnce(n));
    }

    fn start_or_stop(&mut self) {
        let Some(i) = self.chosen() else { return };
        let id = i.id;
        if i.stage == Stage::Working {
            self.ask(TodoAsk::Stop { id });
        } else if self.tree.todo.may_start(id) {
            let env = self.env.clone();
            self.ask(TodoAsk::Start { id, env });
        }
    }

    /// Takes the proposal in view as it is ticked, or puts it away.
    fn accept(&mut self, ready: Option<bool>) {
        let (Some(p), View::Item(id)) = (&self.picks, self.view) else {
            return;
        };
        let change = match ready {
            Some(ready) if p.own || p.count() > 0 => p.accept(ready),
            Some(_) => return self.say("Nothing of it is ticked. n puts it away."),
            None => ItemChange::Refuse,
        };
        self.picks = None;
        self.down = 0;
        self.change(id, change);
    }

    // ------------------------------------------------------------ keys and the mouse

    pub fn paste(&mut self, text: &str) {
        if let Some(e) = &mut self.entry {
            e.insert(text);
        } else if let Some(s) = self.front() {
            s.paste(text);
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> Act {
        if k.kind == KeyEventKind::Release {
            return Act::Nothing;
        }
        if self.entry.is_some() {
            self.entry_key(k);
            return Act::Nothing;
        }
        if let Some(s) = self.front() {
            let c = &s.chat;
            let plain = c.menu.is_none() && c.opened_paste().is_none() && !s.shows_keys;
            if k.code == KeyCode::Esc && plain && s.editor.is_empty() {
                self.go_back();
                return Act::Nothing;
            }
            return match s.key(k) {
                Act::Other => {
                    self.at_chat = self.view == View::Chat;
                    Act::Nothing
                }
                Act::Over | Act::Pair | Act::Follow => Act::Nothing,
                act => act,
            };
        }
        if std::mem::take(&mut self.begun) && k.code == KeyCode::Char('o') {
            self.at_chat = self.talk.is_some();
            return Act::Nothing;
        }
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            match k.code {
                KeyCode::Char('l') => return Act::Repaint,
                KeyCode::Char('z') => return Act::Suspend,
                KeyCode::Char('c') => self.go_back(),
                KeyCode::Char('x') => self.begun = true,
                _ => {}
            }
            return Act::Nothing;
        }
        let sure = self.sure.take();
        if k.modifiers.contains(KeyModifiers::SHIFT)
            && let KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right = k.code
        {
            if self.view != View::Inbox {
                self.shift(k.code);
            }
            return Act::Nothing;
        }
        if self.does(k.code) {
            self.act(k.code, sure);
        } else {
            self.look_around(k.code);
        }
        Act::Nothing
    }

    /// Does what one of the keys at the foot stands for.
    fn act(&mut self, k: KeyCode, sure: Option<u64>) {
        let id = self.chosen().map(|i| i.id);
        if self.picks.is_some() && !self.at_chat {
            match k {
                KeyCode::Enter | KeyCode::Char('r') => return self.accept(Some(true)),
                KeyCode::Char('d') => return self.accept(Some(false)),
                KeyCode::Char('n') => return self.accept(None),
                KeyCode::Char(' ') => return self.tick(),
                KeyCode::Char('e') => return self.edit_part(),
                _ => {}
            }
        }
        match k {
            KeyCode::Esc => self.go_back(),
            KeyCode::Enter if self.view == View::Inbox => self.open_waiting(true),
            KeyCode::Tab | KeyCode::Enter if matches!(self.view, View::Item(_)) => {
                self.at_chat = self.talk.is_some();
            }
            KeyCode::Enter => {
                if let Some(id) = id {
                    self.open_item(id, false);
                }
            }
            KeyCode::Char('c') => self.open_waiting(false),
            KeyCode::Char('i') => {
                if let Some(id) = id {
                    self.open_item(id, true);
                }
            }
            KeyCode::Char('a') => self.begin_adding(),
            KeyCode::Char('e') => {
                if let Some(i) = self.chosen() {
                    let of = Of::Outcome {
                        id: i.id,
                        ready: false,
                    };
                    self.entry = Some(Entry::new(of, &i.outcome));
                }
            }
            KeyCode::Char('t') => {
                if let Some(i) = self.chosen() {
                    self.entry = Some(Entry::new(Of::Title(i.id), title_of(i)));
                }
            }
            KeyCode::Char('r') => self.ready(false),
            KeyCode::Char('R') => self.ready(true),
            KeyCode::Char('d') => {
                if let Some(id) = id {
                    self.change(id, ItemChange::Draft);
                }
            }
            KeyCode::Char('x') => self.drop_item(sure.is_some() && sure == id),
            KeyCode::Char('s') => self.start_or_stop(),
            KeyCode::Char('p') => self.run(),
            KeyCode::Char('+' | '=') => self.at_once(true),
            KeyCode::Char('-') => self.at_once(false),
            KeyCode::Char('y') => self.agree(),
            KeyCode::Char('n') => {
                self.entry = id.map(|id| Entry::new(Of::NotYet(id), ""));
            }
            KeyCode::Char('?') => self.all_keys = !self.all_keys,
            KeyCode::Char(c @ '1'..='9') => self.answer(c as usize - '1' as usize),
            _ => {}
        }
    }

    /// The keys that only go through what is in view.
    fn look_around(&mut self, k: KeyCode) {
        match (self.view, k) {
            (_, KeyCode::PageUp) => self.scroll(8, true),
            (_, KeyCode::PageDown) => self.scroll(8, false),
            (View::Tree, k) => self.walk(k),
            (View::Inbox, KeyCode::Up) => self.choose_waiting(self.at.saturating_sub(1)),
            (View::Inbox, KeyCode::Down) => self.choose_waiting(self.at + 1),
            (View::Item(_), KeyCode::Up | KeyCode::Down) => {
                let up = k == KeyCode::Up;
                match &self.picks {
                    Some(p) => {
                        let last = item::parts(p).saturating_sub(1);
                        self.pick_at = if up {
                            self.pick_at.saturating_sub(1)
                        } else {
                            (self.pick_at + 1).min(last)
                        };
                        self.follow = true;
                    }
                    None => self.scroll(1, up),
                }
            }
            _ => {}
        }
    }

    fn choose_waiting(&mut self, to: usize) {
        self.at = to.min(self.waiting().saturating_sub(1));
        self.follow = true;
        self.down = 0;
    }

    fn walk(&mut self, k: KeyCode) {
        self.follow = true;
        let at = self.tree.at;
        let folds = |t: &Tree| t.todo.under(at).next().map(|i| i.id);
        match k {
            KeyCode::Up => self.tree.step(true),
            KeyCode::Down => self.tree.step(false),
            KeyCode::Home => self.tree.at = self.tree.rows().first().map_or(0, |r| r.id),
            KeyCode::End => self.tree.at = self.tree.rows().last().map_or(0, |r| r.id),
            KeyCode::Left if folds(&self.tree).is_some() && !self.tree.is_folded(at) => {
                self.tree.fold(at, true);
            }
            KeyCode::Left => {
                if let Some(i) = self.tree.todo.item(at).filter(|i| i.parent != 0) {
                    self.tree.at = i.parent;
                }
            }
            KeyCode::Right if self.tree.is_folded(at) => self.tree.fold(at, false),
            KeyCode::Right => self.tree.at = folds(&self.tree).unwrap_or(at),
            _ => {}
        }
    }

    fn scroll(&mut self, by: usize, up: bool) {
        self.follow = false;
        let at = match self.view {
            View::Tree => &mut self.from,
            _ => &mut self.down,
        };
        // Drawing keeps it within what there is.
        *at = if up { at.saturating_sub(by) } else { *at + by };
    }

    pub fn mouse(&mut self, mut m: MouseEvent) {
        let at = Position::new(m.column, m.row);
        if self.chat_area.contains(at)
            && let Some(t) = &mut self.talk
        {
            if matches!(m.kind, MouseEventKind::Down(_)) {
                self.at_chat = true;
            }
            m.column -= self.chat_area.x;
            m.row -= self.chat_area.y;
            return t.screen.mouse(m);
        }
        match m.kind {
            MouseEventKind::ScrollUp => self.scroll(3, true),
            MouseEventKind::ScrollDown => self.scroll(3, false),
            MouseEventKind::Down(MouseButton::Left) => {
                if self.view != View::Chat {
                    self.at_chat = false;
                }
                let hit = self
                    .hits
                    .iter()
                    .find(|h| h.holds(at))
                    .map(|h| h.what.clone());
                if let Some(what) = hit {
                    self.click(what);
                }
            }
            _ => {}
        }
    }

    pub fn draw(&mut self, buf: &mut Buffer, theme: &Theme) -> Option<Position> {
        self.hits.clear();
        self.chat_area = Rect::ZERO;
        let area = buf.area;
        if area.width < 12 || area.height < 6 {
            return None;
        }
        match self.view {
            View::Shut => None,
            View::Tree => self.draw_tree(buf, area, theme),
            View::Inbox => self.draw_inbox(buf, area, theme),
            View::Item(_) | View::Chat => self.draw_item(buf, area, theme),
        }
    }
}

/// Whether the chat of an item is the one in which it is planned.
fn is_planned(i: &Item) -> bool {
    i.draft || i.session.is_empty()
}
