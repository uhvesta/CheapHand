//! The todo tree: agents take what is next in it, each in a session of its own, and what that comes
//! to is written at the item. Beside it stands the inbox, with all that waits for the user.

mod keeper;

use std::iter::once;
use std::path::Path;

use cheaphand_core::{
    Start, Word, item_path, list_sessions, load_about, load_session, now_ms, text::first_line,
    write_whole,
};
use cheaphand_protocol::{
    Command, Event, GoalState, Happened, ItemChange, NewItem, OpenSession, Proposal, Proposed,
    RpcError, Stage, Standing, Step, Todo, Waiting, Way, Why, WhyKind,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::folder::Task;
use crate::hub::Hub;
use crate::live::Live;
use crate::tree;

pub(crate) use keeper::Keeper;
use keeper::{asks, at_work, called, plan_words_of, words_of};

/// What the agent of an item is told by its user's leave: at first, when it is taken up again, and
/// when it stopped without a word.
const BEGIN: &str = "Work on this item until all of what done means holds.";
const GO_ON: &str = "Go on with this item until all of what done means holds.";
const NUDGE: &str = "You stopped, and didn't say that the item is done. If all of what done means holds, say so with the tool todo. If you need something from me, ask. Otherwise go on.";
const NOT_YET: &str = "It isn't done yet.";

/// Why an item stands still that its user stopped. They know that, so it isn't in the inbox.
const BY_HAND: &str = "You stopped it.";

/// A question that waits, of any session.
pub(crate) struct Wait {
    pub session: String,
    pub why: Why,
}

/// What the agent of an item says with its tool.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Says {
    steps: Option<Vec<Step>>,
    link: String,
    later: Option<Piece>,
    done: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Piece {
    title: String,
    outcome: String,
    under: String,
}

/// What the agent of a planning chat proposes.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Proposes {
    title: String,
    outcome: String,
    items: Vec<Piece>,
}

fn read<T: DeserializeOwned>(v: Value, what: &str) -> Result<T, RpcError> {
    serde_json::from_value(v).map_err(|e| RpcError::bad(format!("{what}: {e}.")))
}

/// A proposal with its items by their places in the list, where the model named titles.
fn proposal_of(p: Proposes) -> Result<Proposal, String> {
    let mut items: Vec<Proposed> = Vec::new();
    for i in p.items {
        let title = i.title.trim().to_owned();
        if title.is_empty() {
            return Err("One of the items has no title.".to_owned());
        }
        let under = i.under.trim();
        let above = items.iter().position(|o| o.title == under);
        if !under.is_empty() && above.is_none() {
            return Err(format!(
                "\"{title}\" is to stand under \"{under}\", which isn't among those before it. Leave under out for one that stands right under the item."
            ));
        }
        items.push(Proposed {
            title,
            outcome: i.outcome.trim().to_owned(),
            under: above,
        });
    }
    let p = Proposal {
        title: p.title.trim().to_owned(),
        outcome: p.outcome.trim().to_owned(),
        items,
    };
    if p.is_empty() {
        return Err("There is nothing in it.".to_owned());
    }
    Ok(p)
}

/// Whether every item would meet with it, so that going on with the next is of no use. What may be
/// over by the next one is only taken for that when it comes `again`.
fn stops_all(way: Way, again: bool) -> bool {
    match way {
        Way::Login | Way::Model => true,
        Way::Retry => again,
        Way::None | Way::Compact => false,
    }
}

impl Hub {
    /// Does what a request `todo.NAME` asks for.
    pub(crate) fn in_todo(
        &mut self,
        peer: u64,
        id: &Value,
        name: &str,
        mut p: Value,
    ) -> Result<(), RpcError> {
        if let Ok(env) = serde_json::from_value(p["env"].take()) {
            self.todo.env = env;
        }
        if let Some(why) = self
            .todo
            .broken()
            .filter(|_| !matches!(name, "get" | "add"))
        {
            return Err(RpcError::failed(why));
        }
        let item = p["id"].as_u64().unwrap_or(0);
        let mut done = json!({});
        match name {
            "get" => {
                self.tell_of_todo(peer);
                if let Some(why) = self.todo.broken() {
                    return Err(RpcError::failed(why));
                }
                let task = self.seen_todo();
                self.away(peer, id, task);
                return Ok(());
            }
            "add" => {
                let n: NewItem = read(p, "todo.add")?;
                let new = self.todo.change(|t| t.add(n, now_ms()));
                done = json!({"id": new.map_err(RpcError::failed)?});
            }
            "change" => {
                let c = read(p["change"].take(), "todo.change: \"change\"")?;
                self.change_item(item, c)?;
            }
            "run" => self.run_todo(p["on"].as_bool(), p["at_once"].as_u64())?,
            "start" => self.start_item(item)?,
            "stop" => {
                self.known_item(item)?;
                self.stop_item(item);
            }
            _ => {
                return Err(RpcError {
                    code: RpcError::NO_METHOD,
                    message: format!("There is no method todo.{name}."),
                });
            }
        }
        self.reply(peer, id, Ok(done));
        Ok(())
    }

    fn known_item(&self, id: u64) -> Result<(), RpcError> {
        let there = self.todo.todo().item(id).is_some();
        there
            .then_some(())
            .ok_or_else(|| RpcError::failed("The item is gone."))
    }

    fn run_todo(&mut self, on: Option<bool>, at_once: Option<u64>) -> Result<(), RpcError> {
        let done = self.todo.change(|t| {
            t.at_once = at_once.unwrap_or(t.at_once).max(1);
            if on == Some(true) {
                // What stood still for a reason that is gone by now is tried again.
                let again = |w: &Why| w.kind == WhyKind::Failed || w.text == BY_HAND;
                for i in &mut t.items {
                    if i.stage == Stage::NeedsYou && i.why.as_ref().is_some_and(again) {
                        (i.stage, i.why) = (Stage::Open, None);
                    }
                }
            }
            if let Some(on) = on {
                (t.run, t.paused) = (on, String::new());
            }
            Ok(())
        });
        done.map_err(RpcError::failed)
    }

    /// Begins an item, or goes on with one that stood still, whether the others run or not.
    fn start_item(&mut self, id: u64) -> Result<(), RpcError> {
        self.known_item(id)?;
        let t = self.todo.todo();
        let Some(i) = t.item(id) else { return Ok(()) };
        if at_work(i) {
            return Err(RpcError::failed("An agent is at it already."));
        }
        let why = if i.draft {
            "It is a draft. Say what done means, and mark it as ready."
        } else if let Some(h) = t.held_by(id) {
            return Err(RpcError::failed(format!(
                "\"{}\" above it isn't ready, so nothing in it starts.",
                called(h)
            )));
        } else if t.under(id).next().is_some() {
            "It is done by doing what stands under it."
        } else if i.stage.is_over() {
            "It is over. Open it again first."
        } else {
            return self.take_up(id, String::new());
        };
        Err(RpcError::failed(why))
    }

    /// Gives an item to an agent: the one that was at it, or a new one. It is told `says`, or else to
    /// go on.
    fn take_up(&mut self, id: u64, says: String) -> Result<(), RpcError> {
        let i = self.todo.todo().item(id);
        let session = i.map(|i| i.session.clone()).unwrap_or_default();
        if self.live.get(&session).is_some_and(|l| !l.open()) {
            // It still writes its files.
            self.todo.later.push((id, says));
            self.todo.set(id, Stage::Working, None);
            return Ok(());
        }
        let known = self.live.contains_key(&session);
        let session = if known {
            session
        } else {
            let o = self.item_session(OpenSession {
                item: id,
                ..OpenSession::default()
            })?;
            let new = o.resume.is_empty();
            let mut s = self.start(&o)?;
            if new {
                self.begin_item(id, &mut s);
            }
            let session = self.launch(s)?;
            if new {
                self.works_on(id, &session);
            }
            session
        };
        let begun =
            known || load_session(&self.s.home, &session).is_some_and(|s| s.hears.is_empty());
        let text = match says.is_empty() {
            false => says,
            true if begun => GO_ON.to_owned(),
            true => BEGIN.to_owned(),
        };
        self.todo.nudged.remove(&id);
        self.todo.said.remove(&id);
        self.todo.wrong.remove(&id);
        self.todo.set(id, Stage::Working, None);
        self.tell_item(id);
        self.say_in(&session, text);
        self.announce();
        Ok(())
    }

    /// Says something in a session in the name of its user, who asked for that.
    fn say_in(&mut self, session: &str, text: String) {
        if let Some(l) = self.live.get_mut(session) {
            l.give(0, Command::Prompt { text, queue: false });
            // It has something to do, so it isn't let go of before it gets to it.
            l.told();
        }
    }

    /// An item is worked on in this session from now on.
    pub(crate) fn works_on(&mut self, id: u64, session: &str) {
        let done = self.todo.change(|t| {
            if let Some(i) = t.item_mut(id) {
                session.clone_into(&mut i.session);
            }
            Ok(())
        });
        // Without it the item gets another one next time.
        let _ = done;
        let t = self.todo.todo();
        if let Some(words) = t.item(id).map(|i| words_of(t, i)) {
            // It begins with them.
            self.todo.is_told(id, &words);
        }
    }

    /// Finds out which session it is that somebody wants of an item: the one there is, or a new one
    /// in its folder.
    pub(crate) fn item_session(&mut self, mut o: OpenSession) -> Result<OpenSession, RpcError> {
        if o.item == 0 {
            return Ok(o);
        }
        self.known_item(o.item)?;
        let i = self.todo.todo().item(o.item);
        let session = i.map(|i| i.session.clone()).unwrap_or_default();
        if self.live.contains_key(&session) || load_session(&self.s.home, &session).is_some() {
            o.resume = session;
            return Ok(o);
        }
        let folder = self.todo.folder(&self.s.home, o.item);
        let folder = folder
            .map_err(|e| RpcError::failed(format!("There can't be a folder for it: {e}.")))?;
        o.cwd = folder.display().to_string();
        if o.env.is_empty() {
            o.env.clone_from(&self.todo.env);
        }
        Ok(o)
    }

    /// What a new session of an item begins with.
    pub(crate) fn begin_item(&self, id: u64, s: &mut Start) {
        let t = self.todo.todo();
        let Some(i) = t.item(id) else { return };
        s.item = true;
        s.title = called(i);
        s.hears = format!(
            "This session works on one item of the user's todo tree. Say how far it is with the tool todo as you go. The folder you are in is this item's own: fetch into it what you need.\n\n{}",
            words_of(t, i)
        );
    }

    /// The chat in which an item is planned: the one there is, or a new one.
    pub(crate) fn plan_of(&mut self, id: u64, mut o: OpenSession) -> Result<OpenSession, RpcError> {
        self.known_item(id)?;
        if let Some(there) = self.chat_beside(&o).filter(|_| !o.anew) {
            o.model.clear();
            o.effort.clear();
            o.resume = there;
            return Ok(o);
        }
        if o.env.is_empty() {
            o.env.clone_from(&self.todo.env);
        }
        if o.cwd.is_empty() {
            let chat = self.todo.todo().item(id).map(|i| i.chat.clone());
            // Where the conversation was that it comes from, there is something to look at.
            let from = chat.and_then(|c| load_session(&self.s.home, &c));
            let from = from.map(|s| s.cwd).filter(|c| c.is_dir());
            let at = from.map_or_else(|| self.todo.planning_folder(&self.s.home, id), Ok);
            let at =
                at.map_err(|e| RpcError::failed(format!("There can't be a folder for it: {e}.")))?;
            o.cwd = at.display().to_string();
        }
        Ok(o)
    }

    /// Writes down how an item stands for the chat in which it is planned. Gives the session that it
    /// was made from.
    pub(crate) fn write_item(&self, session: &str, id: u64) -> String {
        let t = self.todo.todo();
        let Some(i) = t.item(id) else {
            return String::new();
        };
        let at = item_path(&self.s.home, session);
        let _ = at.parent().map(std::fs::create_dir_all);
        // Without it the agent only knows less.
        let _ = write_whole(&at, &plan_words_of(t, i));
        i.chat.clone()
    }

    /// The agent of an item hears with its next message if the user changed what it is about.
    pub(crate) fn tell_item(&mut self, id: u64) {
        let t = self.todo.todo();
        let Some(i) = t.item(id) else { return };
        let (session, words) = (i.session.clone(), words_of(t, i));
        if self.todo.is_told(id, &words) {
            return;
        }
        if let Some(l) = self.live.get(&session) {
            let text = format!("The user's item is like this now:\n\n{words}");
            let _ = l.words.send(Word::Heard { text });
        }
    }

    /// Before a message of the user's goes to a session.
    pub(crate) fn before_message(&mut self, session: &str) {
        if let Some(id) = self.todo.todo().of_session(session).map(|i| i.id) {
            self.tell_item(id);
        }
    }

    fn change_item(&mut self, id: u64, c: ItemChange) -> Result<(), RpcError> {
        let at = |t: &Todo| -> Vec<(u64, String)> {
            let on = t.items.iter().filter(|i| at_work(i));
            on.map(|i| (i.id, i.session.clone())).collect()
        };
        let before = at(self.todo.todo());
        let family = self.todo.todo().family(id);
        let of = |t: &Todo| -> Vec<String> {
            let all = family.iter().filter_map(|i| t.item(*i));
            let all = all.map(|i| i.session.clone());
            all.filter(|s| !s.is_empty()).collect()
        };
        let sessions = of(self.todo.todo());
        let (deleted, agreed) = (
            matches!(c, ItemChange::Delete),
            matches!(c, ItemChange::Agree),
        );
        let not_yet = match &c {
            ItemChange::NotYet { text } => Some(text.trim().to_owned()),
            _ => None,
        };
        let words = matches!(c, ItemChange::Title { .. } | ItemChange::Outcome { .. });
        let done = self.todo.change(|t| t.change(id, c, now_ms()));
        done.map_err(RpcError::failed)?;
        let after = at(self.todo.todo());
        for (_, session) in before.iter().filter(|b| !after.contains(b)) {
            if let Some(l) = self.live.get_mut(session) {
                l.give(0, Command::Abort);
            }
        }
        if deleted {
            for s in &sessions {
                // What was done there isn't lost with the item.
                let _ = tree::archive(&self.s.home, s, true, true, &[]);
            }
            self.announce();
        }
        if let Some(s) = sessions.first().filter(|_| agreed) {
            tree::through(&self.s.home, s);
        }
        if words && let Some((_, session)) = after.iter().find(|a| a.0 == id).cloned() {
            let t = self.todo.todo();
            if let Some(words) = t.item(id).map(|i| words_of(t, i))
                && !self.todo.is_told(id, &words)
            {
                self.say_in(
                    &session,
                    format!("I changed the item. It is like this now:\n\n{words}"),
                );
            }
        }
        if let Some(text) = not_yet
            && self.todo.todo().under(id).next().is_none()
        {
            let text = if text.is_empty() {
                NOT_YET.to_owned()
            } else {
                text
            };
            self.take_up(id, text)?;
        }
        Ok(())
    }

    fn stop_item(&mut self, id: u64) {
        let i = self.todo.todo().item(id).filter(|i| at_work(i));
        let Some(session) = i.map(|i| i.session.clone()) else {
            return;
        };
        self.stand_still(id, WhyKind::Stopped, BY_HAND.to_owned());
        self.todo.later.retain(|l| l.0 != id);
        if let Some(l) = self.live.get_mut(&session) {
            l.give(0, Command::Abort);
        }
    }

    /// It goes no further without its user.
    fn stand_still(&mut self, id: u64, kind: WhyKind, text: String) {
        let why = Why {
            kind,
            text,
            at: now_ms(),
            ..Why::default()
        };
        self.todo.set(id, Stage::NeedsYou, Some(why));
    }

    /// Has agents take what is next, as many as may be at work at once.
    pub(crate) fn drive_todo(&mut self) {
        loop {
            let t = self.todo.todo();
            if !t.run || t.working() as u64 >= t.at_once {
                return;
            }
            let Some(id) = t.next().map(|i| i.id) else {
                return;
            };
            if let Err(e) = self.take_up(id, String::new()) {
                self.stand_still(id, WhyKind::Failed, e.message.clone());
                self.pause_todo(e.message);
            }
        }
    }

    fn pause_todo(&mut self, why: String) {
        let _ = self.todo.change(|t| {
            if std::mem::take(&mut t.run) {
                t.paused = why;
            }
            Ok(())
        });
    }

    /// Sessions of items that were closing are closed now.
    pub(crate) fn take_up_later(&mut self) {
        for (id, says) in std::mem::take(&mut self.todo.later) {
            if let Err(e) = self.take_up(id, says) {
                self.stand_still(id, WhyKind::Failed, e.message);
            }
        }
    }

    /// The agent of session `by` says something of its item.
    pub(crate) fn said_of_item(&mut self, by: &str, said: Value) -> Result<String, RpcError> {
        let beside = self.live.get(by).and_then(|l| l.beside.clone());
        let gone = || RpcError::failed("The item is gone. The user took it out of their tree.");
        let id = self.todo.item_of(by, beside.as_ref()).ok_or_else(gone)?;
        self.known_item(id).map_err(|_| gone())?;
        let wrong = |e: serde_json::Error| RpcError::failed(format!("That can't be read: {e}."));
        if beside.is_some() {
            let p = serde_json::from_value(said).map_err(wrong)?;
            let p = proposal_of(p).map_err(RpcError::failed)?;
            self.todo
                .change(|t| {
                    if let Some(i) = t.item_mut(id) {
                        i.proposal = Some(p);
                    }
                    Ok(())
                })
                .map_err(RpcError::failed)?;
            return Ok("The user sees it now, and takes what they want of it.".to_owned());
        }
        let s: Says = serde_json::from_value(said).map_err(wrong)?;
        let mut out = Vec::new();
        self.todo
            .change(|t| {
                if let Some(steps) = s.steps
                    && let Some(i) = t.item_mut(id)
                {
                    i.steps = steps;
                    out.push("The steps are kept.".to_owned());
                }
                if !s.link.trim().is_empty() {
                    t.attach(id, &s.link)?;
                    out.push("The link is attached.".to_owned());
                }
                if let Some(l) = s.later {
                    t.add_later(id, &l.title, &l.outcome, now_ms())?;
                    out.push("It is noted for the user. Leave it to them.".to_owned());
                }
                Ok(())
            })
            .map_err(RpcError::failed)?;
        if !s.done.trim().is_empty() {
            self.todo.said.insert(id, s.done.trim().to_owned());
            out.push("The user hears that it is done once your turn ends.".to_owned());
        }
        if out.is_empty() {
            return Err(RpcError::failed("There is nothing in it."));
        }
        Ok(out.join(" "))
    }

    /// Takes in what happened in a session, for the item that it is about and for the inbox.
    pub(crate) fn mind_todo(&mut self, session: &str, h: &Happened) {
        let main = h.agent.is_none();
        let wait = |kind, text: &str, id: &str, choices: &[_]| Why {
            kind,
            text: text.to_owned(),
            id: id.to_owned(),
            choices: choices.to_vec(),
            at: now_ms(),
        };
        let asked = match &h.event {
            Event::Permission { id, detail, .. } => {
                Some(wait(WhyKind::Permission, detail, id, &[]))
            }
            Event::Question { id, text, choices } => {
                Some(wait(WhyKind::Question, text, id, choices))
            }
            Event::Settled { id, .. } | Event::Answered { id, .. } => {
                self.settled(|w| w.why.id == *id);
                None
            }
            Event::Idle { .. } | Event::Stopped if main => {
                self.settled(|w| w.session == session);
                None
            }
            _ => None,
        };
        if let Some(why) = asked {
            self.waits.push(Wait {
                session: session.to_owned(),
                why,
            });
            self.todo.news = true;
        }
        match self.todo.todo().of_session(session).map(|i| i.id) {
            Some(id) => self.mind_item(id, session, h),
            None if main => self.mind_landing(session, &h.event),
            None => {}
        }
        // One that works on an item waits as long as something waits that it handed off.
        let above = self.above(session).pop();
        let item = above.and_then(|a| Some((self.todo.todo().of_session(&a)?.id, a)));
        if let Some((id, a)) = item {
            let agent = Some(String::new());
            let event = h.event.clone();
            self.mind_item(id, &a, &Happened { agent, event });
        }
    }

    fn settled(&mut self, over: impl Fn(&Wait) -> bool) {
        let before = self.waits.len();
        self.waits.retain(|w| !over(w));
        self.todo.news |= self.waits.len() < before;
    }

    /// What an agent came to that worked by itself, in a session that isn't in the tree.
    fn mind_landing(&mut self, session: &str, e: &Event) {
        let (kind, text) = match e {
            Event::Landed { how, why } if how == "done" => (WhyKind::SaysDone, why),
            Event::Landed { how, why } if how == "failed" => (WhyKind::Failed, why),
            Event::Landed { why, .. } => (WhyKind::Stopped, why),
            Event::Goal {
                state: GoalState::Met,
                text,
                ..
            } => (WhyKind::SaysDone, text),
            Event::Goal {
                state: GoalState::Impossible,
                why,
                ..
            } => (WhyKind::Stopped, why),
            _ => return,
        };
        let beside = self.live.get(session).is_some_and(|l| l.beside.is_some());
        if beside || self.is_looked_at(session) {
            return;
        }
        let why = Why {
            kind,
            text: text.clone(),
            at: now_ms(),
            ..Why::default()
        };
        tree::says(&self.s.home, session, why);
        self.todo.news = true;
    }

    fn mind_item(&mut self, id: u64, session: &str, h: &Happened) {
        let main = h.agent.is_none();
        let t = self.todo.todo();
        let Some(i) = t.item(id) else { return };
        let (stage, waited, draft) = (i.stage, asks(i.why.as_ref()), i.draft);
        let was_at_work = at_work(i);
        let did = i.why.as_ref().filter(|w| w.kind == WhyKind::SaysDone);
        let did = did.map(|w| w.text.clone());
        match &h.event {
            Event::Busy if main => {
                self.todo.wrong.remove(&id);
                // Its user wrote to it by hand. If the agent only answers, it stands as it did.
                if !draft && !stage.is_over() && !was_at_work {
                    self.todo.nudged.insert(id);
                    if let Some(did) = did {
                        self.todo.said.insert(id, did);
                    }
                    self.todo.set(id, Stage::Working, None);
                }
            }
            Event::Answer { text } if main => {
                self.todo.failing = false;
                self.todo.wrong.remove(&id);
                self.todo.last.insert(id, text.clone());
            }
            Event::Error { text, way } if main => {
                // Without a turn there is no end of one to wait for.
                if was_at_work && !self.live.get(session).is_some_and(Live::working) {
                    self.went_wrong(id, text.clone(), *way);
                } else {
                    self.todo.wrong.insert(id, (text.clone(), *way));
                }
            }
            Event::Idle { aborted } if main && was_at_work => {
                self.turn_over(id, session, *aborted);
            }
            Event::Stopped if main && was_at_work && !self.is_stopping() => {
                let later = self.todo.later.iter().any(|l| l.0 == id);
                match self.todo.wrong.remove(&id) {
                    _ if later => {}
                    Some((text, way)) => self.went_wrong(id, text, way),
                    None => self.stand_still(id, WhyKind::Stopped, BY_HAND.to_owned()),
                }
            }
            _ => {
                let mut waits = self.waits.iter();
                let first = waits.find(|w| self.has_under(session, once(&w.session)));
                let why = first.map(|w| w.why.clone());
                if was_at_work && (why.is_some() || waited) {
                    let stage = match why {
                        Some(_) => Stage::NeedsYou,
                        None => Stage::Working,
                    };
                    if self
                        .todo
                        .todo()
                        .item(id)
                        .is_some_and(|i| (i.stage, &i.why) != (stage, &why))
                    {
                        self.todo.set(id, stage, why);
                    }
                }
            }
        }
    }

    /// The turn of an item's agent ended.
    fn turn_over(&mut self, id: u64, session: &str, aborted: bool) {
        if let Some(text) = self.todo.said.remove(&id) {
            return self.stand_still(id, WhyKind::SaysDone, text);
        }
        if let Some((text, way)) = self.todo.wrong.remove(&id) {
            return self.went_wrong(id, text, way);
        }
        if aborted {
            return self.stand_still(id, WhyKind::Stopped, BY_HAND.to_owned());
        }
        if self.live.get(session).is_some_and(Live::has_tasks) {
            // It hears when a command in the background ends, and goes on.
            return self.todo.set(id, Stage::Working, None);
        }
        if self.todo.nudged.insert(id) {
            self.todo.set(id, Stage::Working, None);
            return self.say_in(session, NUDGE.to_owned());
        }
        let last = self.todo.last.remove(&id).unwrap_or_default();
        self.stand_still(id, WhyKind::Stopped, last);
    }

    fn went_wrong(&mut self, id: u64, text: String, way: Way) {
        self.stand_still(id, WhyKind::Failed, text.clone());
        let again = std::mem::replace(&mut self.todo.failing, way == Way::Retry);
        if stops_all(way, again) {
            self.pause_todo(text);
        }
    }

    /// The tree and what waits in open sessions, for whoever asks. The rest is read from the files.
    fn seen_todo(&self) -> Task {
        let seen =
            |s: &str| self.is_looked_at(s) || self.above(s).iter().any(|a| self.is_looked_at(a));
        let waits = self.waits.iter().filter(|w| !seen(&w.session));
        let waits = waits.map(|w| {
            let beside = self.live.get(&w.session).and_then(|l| l.beside.clone());
            let item = self.todo.item_of(&w.session, beside.as_ref()).unwrap_or(0);
            let main = beside.map_or_else(|| w.session.clone(), |b| b.0);
            Waiting {
                title: first_line(&w.why.text, 200),
                why: w.why.clone(),
                session: w.session.clone(),
                chat: self.title_of(&main),
                item,
                review: None,
            }
        });
        Task::Todo {
            inbox: waits.collect(),
            todo: self.todo.todo().clone(),
        }
    }

    /// The user sent comments on what this session's agent did in these checkouts.
    pub(crate) fn told(&mut self, session: &str, roots: &[String]) {
        tree::told(&self.s.home, session, roots);
        self.todo.news = true;
    }

    /// Whether this session works on an item. One that goes on with it after a rewind does so too.
    pub(crate) fn is_of_item(&mut self, session: &str) -> bool {
        let t = self.todo.todo();
        if t.items.is_empty() || session.is_empty() {
            return false;
        }
        let left = load_session(&self.s.home, session).map(|s| s.origin);
        let left = left.filter(|o| o.how == "rewind");
        let item = left.and_then(|o| t.of_session(&o.from)).map(|i| i.id);
        if let Some(id) = item {
            self.works_on(id, session);
            // The rewind may have taken away what it was told.
            self.todo.untold(id);
        }
        self.todo.todo().of_session(session).is_some()
    }

    /// The sessions that work on items.
    pub(crate) fn item_sessions(&self) -> Vec<(String, u64)> {
        let all = self.todo.todo().items.iter();
        let all = all.filter(|i| !i.session.is_empty());
        all.map(|i| (i.session.clone(), i.id)).collect()
    }
}

/// Fills in what the files of the sessions say: the reviews of each item, and all that waits for the
/// user, the latest first.
pub(crate) fn whole(home: &Path, mut t: Todo, mut inbox: Vec<Waiting>) -> Todo {
    for s in list_sessions(home) {
        let about = load_about(home, &s.id);
        let item = t.of_session(&s.id).map(|i| i.id).unwrap_or(0);
        let over = t.item(item).is_some_and(|i| i.stage.is_over());
        if item == 0 && about.standing == Standing::Archived {
            continue;
        }
        let one = |title: &str, why: Why| Waiting {
            title: title.to_owned(),
            why,
            session: s.id.clone(),
            chat: s.called(),
            item,
            review: None,
        };
        for a in about.attachments {
            let Some(r) = &a.review else { continue };
            let why = Why {
                kind: WhyKind::Review,
                text: a.about.clone(),
                at: r.sent,
                ..Why::default()
            };
            if !r.done && !r.told && !over {
                let review = Some(a.clone());
                inbox.push(Waiting {
                    review,
                    ..one(&a.name, why)
                });
            }
            if let Some(i) = t.item_mut(item) {
                i.links.push(a);
            }
        }
        if let Some(w) = about.says.filter(|_| item == 0) {
            inbox.push(one(&s.called(), *w));
        }
    }
    for i in t.items.iter().filter(|i| i.stage == Stage::NeedsYou) {
        let Some(w) = i.why.clone().filter(|w| !asks(Some(w))) else {
            continue;
        };
        let reviewed = |o: &Waiting| o.item == i.id && o.review.is_some();
        if w.text == BY_HAND || w.kind == WhyKind::SaysDone && inbox.iter().any(reviewed) {
            continue;
        }
        inbox.push(Waiting {
            title: called(i),
            why: w,
            session: i.session.clone(),
            item: i.id,
            ..Waiting::default()
        });
    }
    inbox.sort_by_key(|w| std::cmp::Reverse(w.why.at));
    t.inbox = inbox;
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proposal_names_what_an_item_is_under() {
        let read = |v: Value| proposal_of(serde_json::from_value(v).unwrap());
        let p = read(json!({"outcome": " all pay ", "items": [
            {"title": "Pay", "outcome": "a"},
            {"title": "Card", "outcome": "b", "under": "Pay"},
        ]}))
        .unwrap();
        assert_eq!(
            (p.outcome.as_str(), p.items[0].under, p.items[1].under),
            ("all pay", None, Some(0))
        );
        let why = read(json!({"items": [{"title": "Card", "outcome": "b", "under": "Pay"}]}));
        assert!(why.unwrap_err().contains("\"Pay\", which isn't among"));
        assert!(read(json!({})).is_err());
    }

    #[test]
    fn only_what_all_would_meet_stops_all() {
        assert!(stops_all(Way::Login, false) && stops_all(Way::Model, false));
        assert!(!stops_all(Way::Retry, false) && stops_all(Way::Retry, true));
        assert!(!stops_all(Way::None, true) && !stops_all(Way::Compact, true));
    }
}
