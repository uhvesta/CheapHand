//! The intents of the sessions and the inbox: what of them is in view, and what is done with them.
//! An intent shows beside the chat of its session.

use std::time::Duration;

use cheaphand_protocol::{Intent, IntentChange, Intents, NewIntent, Stage, Waiting, WhyKind};
use cheaphand_view::intents::{IntentAsk, Mark, Wish};
use serde_json::Value;
use tca::Effect;

use crate::aside::PageOf;
use crate::desk::{Action, Desk, Desking};

/// How long after the last key the words of an intent go to the server.
const WRITES: Duration = Duration::from_millis(400);

/// How long something has to be there before what is pressed there is meant for it, in milliseconds.
const SETTLED: u64 = 700;

/// What tells an entry of the inbox from the others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Key {
    session: String,
    kind: WhyKind,
    /// Which question it is, or which review.
    question: String,
    review: u64,
}

impl Key {
    pub fn of(w: &Waiting) -> Self {
        Self {
            session: w.session.clone(),
            kind: w.why.kind,
            question: w.why.id.clone(),
            review: w.review.as_ref().map_or(0, |r| r.id),
        }
    }
}

#[derive(Default)]
pub struct Plan {
    pub all: Intents,
    /// Changes with everything here.
    pub rev: u64,
    /// The inbox stands in place of the conversation.
    pub inbox: bool,
    /// The entry of the inbox that is in view, and where in the list it stood.
    entry: Option<Key>,
    at: usize,
    /// Somebody picked it: where there is no room for both, it shows in place of the list.
    pub picked: bool,
    /// What the review that is open was opened from.
    pub reviews: Option<Waiting>,
    /// That review closes once the agent has the comments on it.
    leaves: bool,
    /// What its user wrote and the server doesn't have yet.
    mine: Vec<Mine>,
    /// The session whose intent is being written, or empty.
    pub edits: String,
    /// What the intent says doesn't show beside its chat.
    pub shut: bool,
    /// How many are worked on at once is being changed.
    pub counts: bool,
    /// How often the keys were to go to the tree.
    pub to_tree: u64,
    /// When what is in view gave way to something else by itself.
    turned: Option<u64>,
}

/// An intent as it is being written.
struct Mine {
    id: String,
    text: String,
    sent: bool,
}

/// Where an intent goes from where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shift {
    Up,
    Down,
    /// Under the one before it, or out from under its own.
    In,
    Out,
}

/// Something done with the intents or the inbox.
#[derive(Debug, Clone)]
pub enum Deed {
    Inbox,
    Got(Result<Value, String>),
    Ask(IntentAsk),
    /// The same as what it holds, said to what is in view. It isn't meant for one that came there
    /// under the hand.
    Say(Box<Deed>),
    Did {
        ask: Box<IntentAsk>,
        answer: Result<Value, String>,
    },
    /// What `/intents` asks for in a session.
    Wish {
        session: String,
        wish: Wish,
    },
    /// The intent of a session reads like this now.
    Write {
        id: String,
        text: String,
    },
    Save,
    /// The words of the one in view are to be written, or it is done with that.
    Edit(bool),
    Start(String),
    Run(bool),
    /// Shows how many are worked on at once, to change that, or puts it away.
    Counts,
    /// The next entry of the inbox, or the one before.
    Step {
        back: bool,
    },
    Shift(String, Shift),
    /// Shows an entry of the inbox, or the list again.
    Entry(Option<Key>),
    /// Opens the review of an entry, or the chat that the entry is from.
    Review(Box<Waiting>),
    Chatting(Box<Waiting>),
    /// What the intent in view asks isn't so, and its chat is to say why.
    Missing,
    /// The agent of the session in view is to write its intent from what was said there.
    Make,
    /// Leaves the inbox.
    Leave,
    /// What its user thinks of the review that is open.
    Judge {
        done: bool,
    },
}

impl Plan {
    /// The intent of a session, if it has one.
    pub fn of(&self, session: &str) -> Option<&Intent> {
        self.all.of(session)
    }

    /// Whether there is any intent. Until then nothing says that there is such a thing.
    pub fn is_used(&self) -> bool {
        self.all.intents.iter().any(|i| !i.plain && !i.archived)
    }

    /// The entry of the inbox that is in view, and its place.
    pub fn chosen(&self) -> Option<(usize, &Waiting)> {
        let all = &self.all.inbox;
        let of = |k: &Key| all.iter().position(|w| Key::of(w) == *k);
        let at = self.entry.as_ref().and_then(of);
        // Once one is dealt with, the next takes its place.
        let at = at.unwrap_or(self.at.min(all.len().saturating_sub(1)));
        Some((at, all.get(at)?))
    }

    /// The words that are being written win over what the server has.
    fn take(&mut self, all: Intents) {
        // What nobody looked at yet doesn't keep its place in view.
        let was = self.entry.as_ref().and_then(|_| self.chosen());
        let was = was.map(|c| (c.0, Key::of(c.1)));
        self.all = all;
        for m in &self.mine {
            if let Some(i) = self.all.get_mut(&m.id) {
                i.text.clone_from(&m.text);
            }
        }
        if let Some((at, key)) = was {
            self.at = at;
            let there = self.all.inbox.iter().any(|w| Key::of(w) == key);
            self.picked &= there;
            self.entry = there.then_some(key);
            self.look();
        }
    }

    /// The entry in view stays there, whatever else comes in.
    fn look(&mut self) {
        self.entry = self.chosen().map(|c| Key::of(c.1));
    }

    fn write(&mut self, id: &str, text: String) {
        let Some(i) = self.all.get_mut(id) else {
            return;
        };
        i.text.clone_from(&text);
        self.mine.retain(|m| m.id != id);
        self.mine.push(Mine {
            id: id.to_owned(),
            text,
            sent: false,
        });
    }

    /// The change that takes an intent there, if there is such a place.
    fn shift(&self, id: &str, how: Shift) -> Option<IntentChange> {
        let all = &self.all;
        let shown = |parent: &str| -> Vec<&str> {
            let all = all.under(parent).filter(|i| !i.archived);
            all.map(|i| i.id.as_str()).collect()
        };
        let parent = all.get(id)?.parent.as_str();
        let beside = shown(parent);
        let at = beside.iter().position(|i| *i == id)?;
        let to = |parent: &str, before: Option<&&str>| IntentChange::Move {
            parent: parent.to_owned(),
            before: before.map_or_else(String::new, |b| (*b).to_owned()),
        };
        Some(match how {
            Shift::Up => to(parent, Some(beside.get(at.checked_sub(1)?)?)),
            Shift::Down => {
                beside.get(at + 1)?;
                to(parent, beside.get(at + 2))
            }
            Shift::In => to(beside.get(at.checked_sub(1)?)?, None),
            Shift::Out => {
                let up = all.get(parent)?.parent.as_str();
                let beside = shown(up);
                let at = beside.iter().position(|i| *i == parent)?;
                to(up, beside.get(at + 1))
            }
        })
    }
}

/// Whether the user is to say if it is done.
pub fn is_asked(i: &Intent) -> bool {
    let kind = i.why.as_ref().map(|w| w.kind);
    i.stage == Stage::NeedsYou
        && matches!(
            kind,
            Some(WhyKind::SaysDone | WhyKind::AllDone | WhyKind::Review)
        )
}

impl Desk {
    /// The intent of the session in view.
    pub fn intent_in_view(&self) -> Option<&Intent> {
        let t = self.in_view();
        let here = t.chat.host.is_empty();
        self.plan.of(&t.chat.session).filter(|_| here)
    }

    /// What the buttons on the page are about: an entry of the inbox, or how an intent stands.
    fn asks_in_view(&self) -> Option<(Key, Option<Mark>)> {
        if self.plan.inbox {
            return self.plan.chosen().map(|c| (Key::of(c.1), None));
        }
        let i = self.intent_in_view()?;
        let key = Key {
            session: i.id.clone(),
            ..Key::default()
        };
        Some((key, Some(Mark::of(i))))
    }

    /// The entries of the inbox and the intents, where there are any, and what makes one.
    pub(crate) fn intent_deeds(&self) -> Vec<(&'static str, &'static str, &'static str, Action)> {
        let mut out = vec![(
            "New intent",
            "add task todo plan",
            "",
            Action::Intents(Deed::Ask(IntentAsk::Add(NewIntent::default()))),
        )];
        if self.plan.is_used() {
            let run = self.plan.all.run;
            let name = if run { "Pause" } else { "Run" };
            out.push((name, "agents intents", "", Action::Intents(Deed::Run(!run))));
            out.push((
                "How many at once",
                "agents intents run",
                "",
                Action::Intents(Deed::Counts),
            ));
        }
        if !self.plan.all.inbox.is_empty() {
            out.push((
                "Inbox",
                "waits questions reviews",
                "",
                Action::Intents(Deed::Inbox),
            ));
        }
        out
    }

    /// What can be done with the intent of a session, each with its key in the tree.
    pub(crate) fn intent_offers(&self, id: &str) -> Vec<(&'static str, String, Action)> {
        let all = &self.plan.all;
        let ask = |a| Action::Intents(Deed::Ask(a));
        let change = |change| {
            let session = id.to_owned();
            ask(IntentAsk::Change { session, change })
        };
        let mut out = Vec::new();
        if let Some(i) = self.plan.of(id) {
            let holds = all.holds_others(id);
            if Mark::of(i) == Mark::Working {
                let hint = "its chat and its steps stay".to_owned();
                let session = id.to_owned();
                out.push(("Stop", hint, ask(IntentAsk::Stop { session })));
            }
            if is_asked(i) {
                out.push(("Yes, it's done", String::new(), change(IntentChange::Agree)));
            }
            if i.draft && !i.is_over() {
                let hint = if i.text.is_empty() {
                    "once it says when it's done"
                } else {
                    "an agent takes it when its turn comes"
                };
                let ready = IntentChange::Ready { under: false };
                out.push(("Ready", format!("{hint} (R)"), change(ready)));
            }
            if holds && !i.is_over() && !i.text.is_empty() {
                let ready = IntentChange::Ready { under: true };
                let hint = "all that say when they are done".to_owned();
                out.push(("Ready, with all under it", hint, change(ready)));
            }
            if all.may_start(id) {
                let hint = "only this one".to_owned();
                let start = Action::Intents(Deed::Start(id.to_owned()));
                out.push(("Start now", hint, start));
            }
            if !i.draft && !i.is_over() {
                let hint = "no agent starts it, nor anything under it (D)".to_owned();
                out.push(("Draft", hint, change(IntentChange::Draft)));
            }
            if i.stage == Stage::Done {
                let hint = "it isn't done after all".to_owned();
                out.push(("Open again", hint, change(IntentChange::Reopen)));
            }
        }
        if all.can_undo(id) {
            let session = id.to_owned();
            out.push((
                "Take back the drafts",
                "that its agent laid out last".to_owned(),
                ask(IntentAsk::Undo { session }),
            ));
        }
        out.push((
            "New intent under it",
            if self.plan.of(id).is_some() {
                "a draft, to find out what is wanted (N)".to_owned()
            } else {
                "a draft, to find out what is wanted".to_owned()
            },
            ask(IntentAsk::Add(NewIntent {
                parent: id.to_owned(),
                ..NewIntent::default()
            })),
        ));
        out
    }

    /// Whether the review that is open waits for its user's word, and whether that says that the
    /// intent of its session is done.
    pub fn judged(&self) -> Option<bool> {
        let p = self.page.as_ref()?;
        if !matches!(p.of, PageOf::Review(_)) {
            return None;
        }
        let from = self.plan.reviews.as_ref();
        match self.intent_in_view() {
            Some(i) => (is_asked(i) || from.is_some()).then_some(true),
            None => from.map(|w| self.plan.of(&w.session).is_some()),
        }
    }
}

impl Desking {
    pub(crate) fn get_intents(&self) -> Effect<Action> {
        let (method, params) = IntentAsk::Get.request();
        let answer = self.call("", method, params);
        Effect::future(async move { Action::Intents(Deed::Got(answer.await)) })
            .cancellable("intents", true)
    }

    fn ask_intents(&self, ask: IntentAsk) -> Effect<Action> {
        let (method, params) = ask.request();
        let answer = self.call("", method, params);
        let ask = Box::new(ask);
        Effect::future(async move {
            Action::Intents(Deed::Did {
                ask,
                answer: answer.await,
            })
        })
    }

    pub(crate) fn with_intents(&self, d: &mut Desk, it: Deed) -> Effect<Action> {
        d.plan.rev += 1;
        match it {
            Deed::Inbox => {
                d.plan.picked = false;
                d.lay_inbox();
            }
            Deed::Got(Ok(v)) => {
                if let Ok(all) = serde_json::from_value(v) {
                    let was = d.asks_in_view();
                    d.plan.take(all);
                    if was.is_some() && d.asks_in_view() != was {
                        d.plan.turned = Some(self.world.desktop.now());
                    }
                }
            }
            // A server that has no such thing.
            Deed::Got(Err(_)) => {}
            Deed::Ask(ask) => {
                // What was written before it comes before it.
                let words = self.save_words(d);
                return Effect::merge([words, self.ask_intents(ask)]);
            }
            Deed::Say(it) => {
                let now = self.world.desktop.now();
                if d.plan.turned.is_none_or(|t| now >= t + SETTLED) {
                    return self.with_intents(d, *it);
                }
            }
            Deed::Did { ask, answer } => return self.intents_did(d, *ask, answer),
            Deed::Wish { session, wish } => return self.wish(d, session, wish),
            Deed::Write { id, text } => {
                d.plan.write(&id, text);
                return Effect::future(async {
                    tokio::time::sleep(WRITES).await;
                    Action::Intents(Deed::Save)
                })
                .cancellable("intent words", true);
            }
            Deed::Save => return self.save_words(d),
            Deed::Edit(on) => {
                let id = d.intent_in_view().map(|i| i.id.clone());
                d.plan.edits = id.filter(|_| on).unwrap_or_default();
                d.plan.shut &= !on;
                return self.save_words(d);
            }
            Deed::Start(session) => {
                let env = d.env().clone();
                return self.with_intents(d, Deed::Ask(IntentAsk::Start { session, env }));
            }
            Deed::Run(on) => {
                let env = d.env().clone();
                return self.with_intents(d, Deed::Ask(IntentAsk::Run { on, env }));
            }
            Deed::Counts => {
                d.plan.counts = !d.plan.counts;
                d.sidebar |= d.plan.counts;
            }
            Deed::Step { back } => {
                let at = d.plan.chosen().map_or(0, |c| c.0);
                let to = if back {
                    at.checked_sub(1)
                } else {
                    Some(at + 1)
                };
                let to = to.and_then(|at| d.plan.all.inbox.get(at));
                if let Some(key) = to.map(Key::of) {
                    (d.plan.entry, d.plan.turned) = (Some(key), None);
                }
            }
            Deed::Shift(session, how) => {
                if let Some(change) = d.plan.shift(&session, how) {
                    let ask = IntentAsk::Change { session, change };
                    return self.with_intents(d, Deed::Ask(ask));
                }
            }
            Deed::Entry(key) => {
                d.plan.picked = key.is_some();
                if key.is_some() {
                    (d.plan.entry, d.plan.turned) = (key, None);
                }
            }
            Deed::Review(w) => return self.open_review(d, *w),
            Deed::Chatting(w) => self.to_session(d, &w.session),
            Deed::Missing => d.in_view_mut().chat.flash("Say what is missing."),
            Deed::Make => d.in_view_mut().chat.write_intent(""),
            Deed::Leave => {
                d.plan.inbox = false;
                d.look();
            }
            Deed::Judge { done } => return self.judge(d, done),
        }
        Effect::none()
    }

    fn wish(&self, d: &mut Desk, session: String, wish: Wish) -> Effect<Action> {
        let ask = match wish {
            Wish::Show => {
                d.sidebar = true;
                d.plan.to_tree += 1;
                return Effect::none();
            }
            Wish::Run(on) => return self.with_intents(d, Deed::Run(on)),
            Wish::RunWith(n) => {
                let many = self.with_intents(d, Deed::Ask(IntentAsk::AtOnce(n)));
                return Effect::merge([many, self.with_intents(d, Deed::Run(true))]);
            }
            Wish::New(title) => IntentAsk::Add(NewIntent {
                title,
                ..NewIntent::default()
            }),
            Wish::Undo => IntentAsk::Undo { session },
            Wish::AtOnce(n) => IntentAsk::AtOnce(n),
        };
        self.with_intents(d, Deed::Ask(ask))
    }

    fn intents_did(
        &self,
        d: &mut Desk,
        ask: IntentAsk,
        answer: Result<Value, String>,
    ) -> Effect<Action> {
        if let IntentAsk::Change { session, change } = &ask
            && let IntentChange::Text { text } = change
        {
            let own = |m: &Mine| m.id == *session && m.text == *text;
            if answer.is_ok() {
                d.plan.mine.retain(|m| !own(m));
            }
            // It stays as it was written, and goes with the next change or to the next server.
            for m in d.plan.mine.iter_mut().filter(|m| own(m)) {
                m.sent = false;
            }
        }
        match (ask, answer) {
            (_, Err(why)) => d.in_view_mut().chat.flash(why),
            (IntentAsk::Add(n), Ok(v)) => {
                if let Some(id) = v["session"].as_str() {
                    if d.plan.of(id).is_none() {
                        d.plan.all.intents.push(Intent {
                            id: id.to_owned(),
                            title: n.title,
                            text: n.text,
                            parent: n.parent,
                            draft: true,
                            ..Intent::default()
                        });
                    }
                    self.to_session(d, id);
                }
            }
            (IntentAsk::Undo { .. }, Ok(v)) => {
                if let Some(said) = v["said"].as_str() {
                    d.in_view_mut().chat.flash(said);
                }
            }
            _ => {}
        }
        self.get_intents()
    }

    pub(crate) fn save_words(&self, d: &mut Desk) -> Effect<Action> {
        let mut out = Vec::new();
        for m in d.plan.mine.iter_mut().filter(|m| !m.sent) {
            m.sent = true;
            let change = IntentChange::Text {
                text: m.text.clone(),
            };
            let session = m.id.clone();
            out.push(self.ask_intents(IntentAsk::Change { session, change }));
        }
        Effect::merge(out)
    }

    fn to_session(&self, d: &mut Desk, session: &str) {
        let cwd = d.entry_of(session).map(|s| s.cwd.clone());
        self.go(d, session, &cwd.unwrap_or_default());
    }

    fn open_review(&self, d: &mut Desk, w: Waiting) -> Effect<Action> {
        let Some(a) = w.review.clone() else {
            return Effect::none();
        };
        self.to_session(d, &w.session);
        d.plan.reviews = Some(w);
        self.show_review(d, &a)
    }

    /// The review that is open is done, or it isn't, and its comments say why.
    fn judge(&self, d: &mut Desk, done: bool) -> Effect<Action> {
        let from = d.plan.reviews.clone();
        if !done && d.in_view().unsent() > 0 {
            // It stays open until they are sent, since it says why they weren't.
            d.plan.leaves = true;
            return self.act(d, Action::SendNotes);
        }
        let open =
            |t: &cheaphand_protocol::Thread| t.stands != cheaphand_protocol::Stands::Resolved;
        let told = d.in_view().chat.notes.iter().any(open);
        let id = d.intent_in_view().map(|i| i.id.clone());
        let id = id.or_else(|| {
            let s = &from.as_ref()?.session;
            d.plan.of(s).map(|i| i.id.clone())
        });
        let ask = match (id, from) {
            (None, Some(w)) => IntentAsk::Dealt {
                session: w.session,
                review: w.review.map_or(0, |r| r.id),
            },
            (None, None) => return Effect::none(),
            (Some(session), _) if done => IntentAsk::Change {
                session,
                change: IntentChange::Agree,
            },
            (Some(session), _) if told => IntentAsk::Change {
                session,
                change: IntentChange::NotYet {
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
        self.with_intents(d, Deed::Ask(ask))
    }

    /// Closes the page, and shows again what it was opened from.
    pub(crate) fn close_page(&self, d: &mut Desk) {
        d.turn_to(None);
        d.plan.leaves = false;
        if d.plan.reviews.take().is_some() {
            d.lay_inbox();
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
    /// Shows the inbox in place of the conversation.
    fn lay_inbox(&mut self) {
        self.turn_to(None);
        (self.archive, self.settings) = (None, None);
        self.plan.reviews = None;
        self.plan.inbox = true;
        self.plan.look();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_intent_goes_up_down_in_and_out() {
        let mut p = Plan::default();
        for (id, parent) in [("a", ""), ("b", ""), ("c", "b"), ("d", "")] {
            let n = NewIntent {
                title: id.into(),
                parent: parent.into(),
                ..NewIntent::default()
            };
            p.all.add(id, n, 1).unwrap();
        }
        let to = |id, how| match p.shift(id, how) {
            Some(IntentChange::Move { parent, before }) => Some(format!("{parent}<{before}")),
            _ => None,
        };
        assert_eq!(to("b", Shift::Up).as_deref(), Some("<a"));
        assert_eq!(to("a", Shift::Up), None);
        assert_eq!(to("a", Shift::Down).as_deref(), Some("<d"));
        assert_eq!(to("b", Shift::Down).as_deref(), Some("<"));
        assert_eq!(to("d", Shift::Down), None);
        assert_eq!(to("d", Shift::In).as_deref(), Some("b<"));
        assert_eq!(to("c", Shift::Out).as_deref(), Some("<d"));
        assert_eq!(to("a", Shift::Out), None);
    }

    #[test]
    fn words_that_are_being_written_stay() {
        let mut p = Plan::default();
        p.all.add("a", NewIntent::default(), 1).unwrap();
        let server = p.all.clone();
        p.write("a", "They work".into());
        p.take(server.clone());
        assert_eq!(p.of("a").unwrap().text, "They work");
        p.mine.clear();
        p.take(server);
        assert_eq!(p.of("a").unwrap().text, "");
    }

    #[test]
    fn the_entry_that_was_looked_at_stays_in_view() {
        let waits = |all: &[&str]| Intents {
            inbox: (all.iter())
                .map(|s| Waiting {
                    session: (*s).to_owned(),
                    ..Waiting::default()
                })
                .collect(),
            ..Intents::default()
        };
        let mut p = Plan::default();
        let at = |p: &Plan| p.chosen().unwrap().1.session.clone();
        p.take(waits(&["a"]));
        p.take(waits(&["b", "a"]));
        assert_eq!(at(&p), "b", "nobody saw the first one");
        p.look();
        p.take(waits(&["c", "b", "a"]));
        assert_eq!(at(&p), "b");
        // The one after it takes its place, and stays in turn.
        p.take(waits(&["c", "a"]));
        assert_eq!(at(&p), "a");
        p.take(waits(&["d", "c", "a"]));
        assert_eq!(at(&p), "a");
    }
}
