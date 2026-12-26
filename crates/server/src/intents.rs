//! The intents of sessions: agents take what is next in the tree of them, each in its own session,
//! and what that comes to is written at the intent. Beside it stands the inbox, with all that waits
//! for the user.

mod keeper;
mod old;
mod words;

use std::collections::BTreeMap;
use std::iter::once;
use std::path::{Path, PathBuf};

use cheaphand_core::{
    Word, above_path, aim_path, drop_empty_space, drop_session, edit_session, left_for,
    list_sessions, load_about, load_session, make_named_space, millicredits_of, now_ms, read_about,
    save_about, sends_of, space_of, take_trees,
    text::{first_line, plural},
    write_session,
};
use cheaphand_protocol::{
    About, AboutChange, Command, Event, FieldKind, GoalState, Happened, Intent, IntentChange,
    IntentTo, Intents, Laid, NewIntent, RpcError, Stage, Standing, Step, Waiting, Way, Why,
    WhyKind, parts_of, title_line,
};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::folder::Task;
use crate::hub::Hub;
use crate::live::Live;
use crate::tree;

pub(crate) use keeper::Keeper;
use keeper::{asks, parent_of};
use words::write_words;

/// What the agent of a session hears first that was made with an intent.
const HEARS: &str = "The user has a tree of sessions, and this one stands in it.";

/// What the agent of an intent is told by its user's leave: when it begins or is taken up again, and
/// when it stopped without a word.
const BEGIN: &str = "Work on the intent of this session until all of what done means holds.";
const NUDGE: &str = "You stopped, and didn't say that it is done. If all of what done means holds, say so with the tool progress. If you need something from me, ask. Otherwise go on.";
const NOT_YET: &str = "It isn't done yet.";
const CHANGED: &str = "I changed the intent of this session.";

/// Why one stands still that its user stopped. They know that, so it isn't in the inbox.
const BY_HAND: &str = "You stopped it.";
/// Why one goes no further, and why nothing is begun any more.
const SPENT: &str = "The AI credits that you allow in the settings are used up. Start it again to give it as many more.";
const ALL_SPENT: &str = "The AI credits that you allow in the settings are used up. Run gives the agents as many again.";

/// What an agent is told that calls its tool some other way.
const TAKES: &str = "It takes steps: a list of {text, state: open, doing or done}, link: a text, later: {title, and intent or open}, and done: a text.";
/// Longest title that is made of what an intent says.
const TITLE: usize = 60;

/// What an intent is called by what it says: by what is wanted, or else by when it is done.
fn title_by(text: &str) -> Option<String> {
    let all = parts_of(text);
    let (_, what) = all.iter().find(|p| p.0 == "What").or(all.first())?;
    let title = first_line(what, TITLE);
    Some(title.trim_end_matches('.').to_owned()).filter(|t| !t.is_empty())
}

/// A question that waits, of any session.
pub(crate) struct Wait {
    pub session: String,
    pub why: Why,
}

/// How far the agent of a session says that it is, with its tool.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Says {
    steps: Option<Vec<Said<Step>>>,
    link: String,
    later: Option<Said<Later>>,
    done: String,
}

/// What a model writes as the thing itself, or as its words alone. The schema of the tool only names
/// the parts, to be short.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Said<T> {
    Words(String),
    Whole(T),
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Later {
    title: String,
    intent: String,
    open: String,
}

fn read<T: DeserializeOwned>(v: Value, what: &str) -> Result<T, RpcError> {
    serde_json::from_value(v).map_err(|e| RpcError::bad(format!("{what}: {e}.")))
}

/// Whether every intent would meet with it, so that going on with the next is of no use. What may be
/// over by the next one is only taken for that when it comes `again`.
fn stops_all(way: Way, again: bool) -> bool {
    match way {
        Way::Login | Way::Model => true,
        Way::Retry => again,
        Way::None | Way::Compact => false,
    }
}

/// Writes down a session with an intent that nobody has opened yet, under another one.
fn write_new(home: &Path, title: &str, parent: &str) -> Result<String, String> {
    let wrong = |e| format!("The session can't be written down: {e}.");
    let id = write_session(home, title, Path::new(""), HEARS).map_err(wrong)?;
    put_under(home, &id, parent).map_err(wrong)?;
    Ok(id)
}

fn put_under(home: &Path, id: &str, parent: &str) -> std::io::Result<()> {
    let parent = if parent.is_empty() { "-" } else { parent };
    let about = About {
        parent: parent.to_owned(),
        ..read_about(home, id)?
    };
    save_about(home, id, &about)
}

/// Why nothing is done in this one now.
fn held(t: &Intents, id: &str) -> Option<String> {
    if t.of(id)?.draft {
        return Some("It is a draft. Say what done means, and mark it as ready.".to_owned());
    }
    let above = t.held_by(id)?;
    Some(format!(
        "\"{}\" above it isn't ready, so nothing in it starts.",
        above.title
    ))
}

impl Hub {
    /// Does what a request `intents.NAME` asks for.
    pub(crate) fn in_intents(
        &mut self,
        peer: u64,
        id: &Value,
        name: &str,
        mut p: Value,
    ) -> Result<(), RpcError> {
        if let Ok(env) = serde_json::from_value::<BTreeMap<_, _>>(p["env"].take()) {
            self.intents.env = env.into();
        }
        let broken = self.intents.broken().map(RpcError::failed);
        if let Some(why) = broken.filter(|_| !matches!(name, "get" | "add")) {
            return Err(why);
        }
        let session = p["session"].as_str().unwrap_or_default().to_owned();
        let mut done = json!({});
        match name {
            "get" => {
                self.tell_of_intents(peer);
                if let Some(why) = self.intents.broken() {
                    return Err(RpcError::failed(why));
                }
                let task = self.seen_intents();
                self.away(peer, id, task);
                return Ok(());
            }
            "add" => {
                let n: NewIntent = read(p, "intents.add")?;
                done = json!({"session": self.add_intent(n).map_err(RpcError::failed)?});
            }
            "change" => {
                let c = read(p["change"].take(), "intents.change: \"change\"")?;
                self.change_intent(&session, c)?;
            }
            "run" => self.run_intents(p["on"].as_bool(), p["at_once"].as_u64())?,
            "start" => self.start_intent(&session)?,
            "stop" => {
                self.known_intent(&session)?;
                self.stop_intent(&session);
            }
            "laid" => {
                let name = p["name"].as_str().unwrap_or_default();
                let from = sends_of(&self.s.home, &session);
                // Another of its commands may leave one at the same time, and hears of its own.
                let told = match take_trees(&from, Some(name)).pop() {
                    Some(list) => self.lay(&session, &list).map_err(RpcError::failed)?,
                    None => String::new(),
                };
                done = json!({"told": told});
            }
            "undo" => {
                let said = self.undo_lot(&session)?;
                done = json!({"said": said});
            }
            _ => {
                return Err(RpcError {
                    code: RpcError::NO_METHOD,
                    message: format!("There is no method intents.{name}."),
                });
            }
        }
        self.reply(peer, id, Ok(done));
        Ok(())
    }

    fn known_intent(&self, id: &str) -> Result<(), RpcError> {
        let there = self.intents.all().of(id).is_some();
        there
            .then_some(())
            .ok_or_else(|| RpcError::failed("That session has no intent here."))
    }

    /// Makes a session with an intent, which is a draft, and gives its id.
    fn add_intent(&mut self, n: NewIntent) -> Result<String, String> {
        if !n.parent.is_empty() && load_session(&self.s.home, &n.parent).is_none() {
            return Err(
                "The session it is to stand under is gone, or nothing was said in it yet."
                    .to_owned(),
            );
        }
        // What is refused leaves no session behind.
        let n = n.trimmed()?;
        self.intents.hold(&n.parent);
        let id = write_new(&self.s.home, &n.title, &n.parent)?;
        let done = self.intents.change(|t| t.add(&id, n, now_ms()));
        self.or_drop(std::slice::from_ref(&id), done)?;
        self.announce();
        Ok(id)
    }

    /// Takes the sessions `new` away again where their intents can't be kept, which whoever wanted them
    /// hears.
    fn or_drop(&mut self, new: &[String], done: Result<(), String>) -> Result<(), String> {
        if done.is_err() {
            for id in new {
                let _ = drop_session(&self.s.home, id);
            }
            self.intents.refresh();
        }
        done
    }

    fn run_intents(&mut self, on: Option<bool>, at_once: Option<u64>) -> Result<(), RpcError> {
        if on == Some(true) {
            self.look_at_servers();
            self.intents.count_anew();
        }
        let done = self.intents.change(|t| {
            t.at_once = at_once.unwrap_or(t.at_once).max(1);
            if on == Some(true) {
                // What stood still for a reason that is gone by now is tried again.
                let again =
                    |w: &Why| w.kind == WhyKind::Failed || [BY_HAND, SPENT].contains(&&*w.text);
                for i in &mut t.intents {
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

    /// Has an agent begin one, or go on with one that stood still, whether the others run or not.
    fn start_intent(&mut self, id: &str) -> Result<(), RpcError> {
        self.known_intent(id)?;
        let t = self.intents.all();
        let Some(i) = t.of(id) else { return Ok(()) };
        if i.at_work() {
            return Err(RpcError::failed("An agent is at it already."));
        }
        if let Some(why) = held(t, id) {
            return Err(RpcError::failed(why));
        }
        let why = if t.holds_others(id) {
            "It is done by doing what stands under it."
        } else if i.is_over() {
            "It is over. Open it again first."
        } else {
            return self.take_up(id, BEGIN.to_owned());
        };
        Err(RpcError::failed(why))
    }

    /// Gives an intent to the agent of its session, which is told `says`.
    fn take_up(&mut self, id: &str, says: String) -> Result<(), RpcError> {
        if self.live.get(id).is_some_and(|l| !l.open()) {
            // It still writes its files.
            self.intents.later.push((id.to_owned(), says));
            self.intents.set(id, Stage::Working, None);
            return Ok(());
        }
        if !self.live.contains_key(id) {
            let o = cheaphand_protocol::OpenSession {
                resume: id.to_owned(),
                env: self.intents.env.clone().into(),
                ..Default::default()
            };
            let s = self.start(&o)?;
            self.launch(s)?;
        }
        self.intents.nudged.remove(id);
        self.intents.said.remove(id);
        self.intents.wrong.remove(id);
        self.intents.only_asked.remove(id);
        self.intents.spent.remove(id);
        if !self.intents.counted.contains_key(id) {
            let used = millicredits_of(&self.s.home, id);
            self.intents.count(id, used);
        }
        self.intents.set(id, Stage::Working, None);
        self.write_intent(id);
        self.say_in(id, says);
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

    /// Sees to it that a session with an intent has a folder to work in: one of its own, in that of
    /// the one above it if that has one. It is made at first use.
    pub(crate) fn house(&self, id: &str) -> Result<(), RpcError> {
        let home = &self.s.home;
        let Some(s) = load_session(home, id).filter(|s| s.cwd.as_os_str().is_empty()) else {
            return Ok(());
        };
        let t = self.intents.all();
        if t.of(id).is_none() {
            return Ok(());
        }
        let own = |i: &&cheaphand_protocol::Intent| !i.plain;
        let above = t.above(id).into_iter().take_while(own);
        let above = above.filter_map(|i| load_session(home, &i.id));
        let above = above.map(|s| s.cwd).find(|c| space_of(home, c).is_some());
        let taken: Vec<PathBuf> = list_sessions(home).into_iter().map(|s| s.cwd).collect();
        let at = make_named_space(home, above.as_deref(), &s.title, |at| {
            taken.iter().any(|t| t == at)
        });
        at.and_then(|at| edit_session(home, id, |s| s.cwd = at))
            .map_err(|e| RpcError::failed(format!("There can't be a folder for it: {e}.")))
    }

    /// Writes down how the intent of a session stands, which its agent hears with the next message.
    fn write_intent(&self, id: &str) {
        let t = self.intents.all();
        if let Some(i) = t.of(id) {
            if !i.parent.is_empty() {
                self.write_down_to(&i.parent, above_path(&self.s.home, id));
            }
            write_words(&self.s.home, t, i);
        }
    }

    /// Before a message of the user's goes to a session.
    pub(crate) fn before_message(&mut self, session: &str) {
        if self.intents.all().of(session).is_some() {
            self.write_intent(session);
            self.is_minded(session);
        }
        if self.intents.is_news_to(session) {
            let under = self.intents.all().words_under(session);
            let text = if under.is_empty() {
                "Nothing stands under this session any more.".to_owned()
            } else {
                format!(
                    "What stands under this session is different. It is like this now:\n\n{under}"
                )
            };
            self.hears(session, text);
        }
    }

    /// Its user has something to do with it now, so it isn't only laid out any more.
    pub(crate) fn is_minded(&mut self, session: &str) {
        if self.intents.all().of(session).is_some_and(|i| i.laid) {
            let _ = self.intents.change(|t| {
                if let Some(i) = t.get_mut(session) {
                    i.laid = false;
                }
                Ok(())
            });
        }
    }

    fn hears(&self, session: &str, text: String) {
        if let Some(l) = self.live.get(session) {
            let _ = l.words.send(Word::Heard { text });
        }
    }

    fn change_intent(&mut self, id: &str, c: IntentChange) -> Result<(), RpcError> {
        self.known_intent(id)?;
        let at = |t: &Intents| -> Vec<String> {
            let on = t.intents.iter().filter(|i| i.at_work());
            on.map(|i| i.id.clone()).collect()
        };
        let before = at(self.intents.all());
        if matches!(c, IntentChange::NotYet { .. })
            && let Some(why) = held(self.intents.all(), id)
        {
            return Err(RpcError::failed(why));
        }
        if let IntentChange::Text { text } = &c
            && self
                .intents
                .all()
                .of(id)
                .is_some_and(|i| i.title.is_empty())
            && let Some(text) = title_by(text)
        {
            // Else it is called by the first thing that its agent is told, as all of them are.
            self.change_intent(id, IntentChange::Title { text })?;
        }
        match &c {
            IntentChange::Move { parent, .. } => self.move_session(id, parent)?,
            IntentChange::Title { text } => self.rename(id, text),
            _ => {}
        }
        let agreed = matches!(c, IntentChange::Agree);
        let words = matches!(c, IntentChange::Text { .. });
        let not_yet = match &c {
            IntentChange::NotYet { text } => Some(text.trim().to_owned()),
            _ => None,
        };
        let done = self.intents.change(|t| t.change(id, c, now_ms()));
        done.map_err(RpcError::failed)?;
        let after = at(self.intents.all());
        for session in before.iter().filter(|b| !after.contains(b)) {
            self.halt(session);
        }
        if agreed {
            tree::through(&self.s.home, id);
        }
        if words && after.iter().any(|a| a == id) {
            self.write_intent(id);
            self.say_in(id, CHANGED.to_owned());
        }
        if let Some(text) = not_yet.filter(|_| !self.intents.all().holds_others(id)) {
            let text = if text.is_empty() {
                NOT_YET.to_owned()
            } else {
                text
            };
            self.take_up(id, text)?;
        }
        self.announce();
        Ok(())
    }

    fn move_session(&mut self, id: &str, parent: &str) -> Result<(), RpcError> {
        let parent = if parent.is_empty() { "-" } else { parent };
        let c = AboutChange::Move {
            parent: parent.to_owned(),
        };
        tree::change(&self.s.home, id, self.live.contains_key(id), c)?;
        self.intents.hold(parent);
        Ok(())
    }

    fn rename(&mut self, id: &str, title: &str) {
        let title = title_line(title);
        if title.is_empty() {
            return;
        }
        match self.live.get(id) {
            Some(l) => drop(l.words.send(Word::Called { title })),
            None => {
                let new = |s: &mut cheaphand_core::SessionInfo| {
                    (s.title, s.named) = (title, true);
                };
                let _ = edit_session(&self.s.home, id, new);
            }
        }
    }

    /// What the user or the skill intent does with the intent of a session as with any other, for one
    /// that stands in the tree. Whether it is one.
    pub(crate) fn takes_intent(&mut self, session: &str, to: IntentTo, text: &str) -> bool {
        if self.intents.all().of(session).is_none() {
            return false;
        }
        let text = match to {
            IntentTo::Pin | IntentTo::Draft if !text.trim().is_empty() => text.to_owned(),
            IntentTo::Clear => String::new(),
            _ => return true,
        };
        let _ = self.change_intent(session, IntentChange::Text { text });
        true
    }

    /// The agent of a draft wrote down what was found out.
    pub(crate) fn fill_in(&mut self, session: &str, text: &str) {
        let draft = |i: &&cheaphand_protocol::Intent| i.draft && !i.is_over();
        if self.intents.all().of(session).filter(draft).is_none() {
            return;
        }
        let named = load_session(&self.s.home, session).is_some_and(|s| s.named);
        if let Some(title) = title_by(text).filter(|_| !named) {
            self.rename(session, &title);
        }
        let text = text.to_owned();
        let _ = self.change_intent(session, IntentChange::Text { text });
    }

    /// A session is called something else.
    pub(crate) fn mind_title(&mut self, session: &str, title: &str) {
        if self
            .intents
            .all()
            .get(session)
            .is_some_and(|i| i.title != title)
        {
            let _ = self.intents.change(|t| {
                if let Some(i) = t.get_mut(session) {
                    title.clone_into(&mut i.title);
                    i.laid = false;
                }
                Ok(())
            });
        }
    }

    /// Takes in what the agent of a session laid out under it, where its command didn't have that done
    /// itself.
    pub(crate) fn mind_laid(&mut self, session: &str) {
        let from = sends_of(&self.s.home, session);
        if !from.exists() {
            return;
        }
        for list in take_trees(&from, None) {
            let text = match self.lay(session, &list) {
                Ok(text) => text,
                Err(why) => why,
            };
            // For one that works for another here, the agent of that hears it.
            let up = self.above(session).pop();
            let text = match &up {
                Some(_) => format!("What `{}` laid out: {text}", self.title_of(session)),
                None => text,
            };
            self.tell(up.as_deref().unwrap_or(session), Word::Came { text });
        }
    }

    /// Makes sessions of what an agent laid out. Gives what it is told of that.
    fn lay(&mut self, by: &str, list: &[Laid]) -> Result<String, String> {
        if self.live.get(by).is_some_and(|l| l.beside.is_some()) {
            return Err("This is a chat beside a session, and nothing can stand under it. Ask the user to have it laid out in that session.".to_owned());
        }
        let home = self.s.home.clone();
        self.intents.hold(by);
        let mut t = self.intents.all().clone();
        if t.get(by).is_none() {
            return Err("This session isn't kept, so nothing can stand under it.".to_owned());
        }
        // Their ids are given first, so that a refusal leaves nothing behind.
        let mut n = 0;
        let new = || {
            n += 1;
            format!("new-{n}")
        };
        let mut lot = t.lay(by, list, new, now_ms())?;
        for (id, ..) in &lot.prompts {
            if load_about(&home, id).prompt.theirs {
                return Err(format!(
                    "Nothing was laid out. The user has changed the instructions of \"{}\" and they are theirs now. Leave them out, and say what you would change there.",
                    t.get(id).map_or("", |i| &i.title)
                ));
            }
        }
        let mut ids: Vec<(String, String)> = Vec::new();
        for new in &lot.added {
            let i = t.get(new).cloned().unwrap_or_default();
            let parent = ids.iter().find(|n| n.0 == i.parent);
            let parent = parent.map_or(i.parent, |n| n.1.clone());
            ids.push((new.clone(), write_new(&home, &i.title, &parent)?));
        }
        for (new, id) in &ids {
            for i in &mut t.intents {
                for at in [&mut i.id, &mut i.parent] {
                    if at == new {
                        at.clone_from(id);
                    }
                }
            }
        }
        for (at, ..) in &mut lot.prompts {
            if let Some(id) = ids.iter().find(|n| n.0 == *at) {
                at.clone_from(&id.1);
            }
        }
        lot.added = ids.into_iter().map(|n| n.1).collect();
        let named = load_session(&home, by).is_some_and(|s| s.named);
        for (was, i) in &mut lot.changed {
            if i.id == by && named {
                // The user gave it its title.
                i.title.clone_from(&was.title);
                if let Some(own) = t.get_mut(by) {
                    own.title.clone_from(&was.title);
                }
            } else if was.title != i.title {
                self.rename(&i.id, &i.title);
            }
        }
        let goal = lot
            .changed
            .iter()
            .any(|(was, i)| i.id == by && was.text != i.text);
        let done = self.intents.change(|all| {
            *all = t;
            Ok(())
        });
        self.or_drop(&lot.added, done)?;
        // The rest is there by now, so what can't be written is only told.
        let mut not = Vec::new();
        lot.prompts.retain_mut(
            |(id, was, now)| match tree::instruct(&home, id, now.clone()) {
                Ok(had) => {
                    *was = had;
                    true
                }
                Err(why) => {
                    let title = self.intents.all().get(id).map_or("", |i| &i.title);
                    not.push(format!("\n\n\"{title}\" didn't get its prompt: {why}"));
                    false
                }
            },
        );
        self.intents.laid(by, lot);
        self.announce();
        let under = self.intents.all().words_under(by);
        let mut told = if goal {
            "The goal of this session is written down. ".to_owned()
        } else {
            String::new()
        };
        told.push_str(&if under.is_empty() {
            "Nothing stands under it yet.".to_owned()
        } else {
            format!("What stands under this session now:\n\n{under}")
        });
        told.push_str(&not.concat());
        Ok(told)
    }

    /// Takes back what the agent of a session laid out last. Gives what there is to say of that.
    fn undo_lot(&mut self, by: &str) -> Result<String, RpcError> {
        let lot = self.intents.lot(by).cloned().unwrap_or_default();
        if lot.added.is_empty() && lot.changed.is_empty() && lot.prompts.is_empty() {
            return Err(RpcError::failed(
                "Nothing was laid out here that could be taken back.",
            ));
        }
        // One that is open, or that something else stands under, stays too.
        let holds: Vec<_> = list_sessions(&self.s.home)
            .iter()
            .map(|s| parent_of(&self.s.home, &s.id))
            .collect();
        let open = |id: &str| self.live.contains_key(id);
        let kept = |id: &&String| {
            let t = self.intents.all();
            let own = t.under(id).filter(|i| !i.plain).count();
            open(id) || holds.iter().filter(|h| h == id).count() > own
        };
        let kept: Vec<_> = lot.added.iter().filter(kept).cloned().collect();
        for id in kept {
            self.is_minded(&id);
        }
        let mut done = Default::default();
        let took = self.intents.change(|t| {
            done = t.undo(&lot, now_ms());
            Ok(())
        });
        took.map_err(RpcError::failed)?;
        let (gone, back, stay) = done;
        for i in &back {
            self.rename(&i.id, &i.title);
            if i.plain {
                let _ = std::fs::remove_file(aim_path(&self.s.home, &i.id));
            }
        }
        // One that stays keeps what it was given.
        let stays = |id: &String| {
            let changed = lot.changed.iter().any(|(was, _)| was.id == *id);
            let is_back = back.iter().any(|b| b.id == *id);
            lot.added.contains(id) || changed && !is_back
        };
        for (id, was, now) in lot.prompts.iter().rev().filter(|p| !stays(&p.0)) {
            if load_about(&self.s.home, id).prompt == *now {
                let _ = tree::instruct(&self.s.home, id, was.clone());
            }
        }
        for id in &gone {
            if let Some(s) = load_session(&self.s.home, id) {
                drop_empty_space(&self.s.home, &s.cwd);
            }
            // Its record is only one more line in a list if it stays.
            let _ = drop_session(&self.s.home, id);
        }
        self.intents.laid(by, Default::default());
        self.hears(by, "The user took back what you laid out last, but for what they had to do with themselves.".to_owned());
        let mut said = format!("Took back {}", plural(gone.len() + back.len(), "draft"));
        if stay > 0 {
            said.push_str(&format!(
                ". {stay} {}, since you had to do with {}",
                if stay == 1 { "stays" } else { "stay" },
                if stay == 1 { "it" } else { "them" }
            ));
        }
        said.push('.');
        self.say(by, Event::Note { text: said.clone() });
        self.announce();
        Ok(said)
    }

    fn stop_intent(&mut self, id: &str) {
        if !self.intents.all().of(id).is_some_and(Intent::at_work) {
            return;
        }
        self.stand_still(id, WhyKind::Stopped, BY_HAND.to_owned());
        self.intents.later.retain(|l| l.0 != id);
        self.halt(id);
    }

    /// Stops the agent of a session, which nothing but a message has go on.
    fn halt(&mut self, id: &str) {
        if let Some(l) = self.live.get_mut(id) {
            l.halt();
        }
    }

    /// These were put away though something is at work there, which their user was asked about.
    pub(crate) fn stop_away(&mut self, ids: &[String]) {
        for id in ids {
            self.stop_intent(id);
            if self.live.get(id).is_some_and(|l| l.handed.is_some()) {
                let _ = self.give(0, id, Command::Abort);
            } else {
                self.halt(id);
            }
        }
    }

    /// It goes no further without its user.
    fn stand_still(&mut self, id: &str, kind: WhyKind, text: String) {
        let why = Why {
            kind,
            text,
            at: now_ms(),
            ..Why::default()
        };
        self.intents.set(id, Stage::NeedsYou, Some(why));
    }

    /// Has agents take what is next, as many as may be at work at once.
    pub(crate) fn drive_intents(&mut self) {
        loop {
            let t = self.intents.all();
            if self.intents.at_rest || !t.run || t.working() as u64 >= t.at_once {
                return;
            }
            let Some(id) = t.next().map(|i| i.id.clone()) else {
                self.intents.at_rest = true;
                return;
            };
            if let Err(e) = self.take_up(&id, BEGIN.to_owned()) {
                self.stand_still(&id, WhyKind::Failed, e.message.clone());
                self.pause_intents(e.message);
            }
        }
    }

    /// What agents may use since their user had them run is used up. Those at work come to an end.
    fn out_of_credits(&mut self) {
        self.pause_intents(ALL_SPENT.to_owned());
        let at_work = self.intents.all().intents.iter();
        let at_work = at_work.filter(|i| i.at_work()).map(|i| i.id.clone());
        for id in at_work.collect::<Vec<_>>() {
            if let Some(l) = self.live.get_mut(&id) {
                l.give(0, Command::WrapUp);
            }
        }
    }

    fn pause_intents(&mut self, why: String) {
        let _ = self.intents.change(|t| {
            if std::mem::take(&mut t.run) {
                t.paused = why;
            }
            Ok(())
        });
    }

    /// Goes on with those whose sessions were just closing.
    pub(crate) fn take_up_later(&mut self) {
        for (id, says) in std::mem::take(&mut self.intents.later) {
            // Its user may have taken it back meanwhile.
            if !self.intents.all().of(&id).is_some_and(Intent::at_work) {
                continue;
            }
            if let Err(e) = self.take_up(&id, says) {
                self.stand_still(&id, WhyKind::Failed, e.message);
            }
        }
    }

    /// Takes in how far an agent says that it is. Gives what it is told.
    pub(crate) fn progress(&mut self, session: &str, said: Value) -> Result<String, RpcError> {
        let s: Says = serde_json::from_value(said).map_err(|_| RpcError::bad(TAKES))?;
        let i = self.intents.all().of(session);
        let i = i.ok_or_else(|| RpcError::failed("This session has no intent any more."))?;
        if i.draft {
            return Err(RpcError::failed(
                "The intent of this session is a draft, so there is nothing to do for it yet.",
            ));
        }
        let mut out = Vec::new();
        if let Some(steps) = s.steps {
            let steps: Vec<_> = steps
                .into_iter()
                .map(|s| match s {
                    Said::Whole(s) => s,
                    Said::Words(text) => Step {
                        text,
                        ..Step::default()
                    },
                })
                .collect();
            let kept = self.intents.change(|t| {
                if let Some(i) = t.get_mut(session) {
                    i.steps = steps;
                }
                Ok(())
            });
            kept.map_err(RpcError::failed)?;
            out.push("The steps are kept.");
        }
        if !s.link.trim().is_empty() {
            let attach = AboutChange::Attach { target: s.link };
            tree::change(&self.s.home, session, true, attach)?;
            self.announce();
            out.push("The link is attached.");
        }
        if let Some(l) = s.later {
            let l = match l {
                Said::Whole(l) => l,
                Said::Words(title) => Later {
                    title,
                    ..Later::default()
                },
            };
            self.note_later(session, l).map_err(RpcError::failed)?;
            out.push("It is noted for the user. Leave it to them.");
        }
        if !s.done.trim().is_empty() {
            let done = s.done.trim().to_owned();
            self.intents.said.insert(session.to_owned(), done);
            out.push("The user hears that it is done once your turn ends.");
        }
        if out.is_empty() {
            return Err(RpcError::failed("There is nothing in it."));
        }
        Ok(out.join(" "))
    }

    fn note_later(&mut self, by: &str, l: Later) -> Result<(), String> {
        let n = NewIntent {
            title: l.title,
            text: l.intent,
            open: l.open,
            ..NewIntent::default()
        };
        let n = n.trimmed()?;
        if n.title.is_empty() {
            return Err("It has no title.".to_owned());
        }
        let parent = self.intents.all().get(by).map(|i| i.parent.clone());
        let id = write_new(&self.s.home, &n.title, &parent.unwrap_or_default())?;
        let done = self.intents.change(|t| t.add_later(by, &id, n, now_ms()));
        self.or_drop(&[id], done)?;
        self.announce();
        Ok(())
    }

    /// Takes in what happened in a session, for its intent and for the inbox.
    pub(crate) fn mind_intents(&mut self, session: &str, h: &Happened) {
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
            Event::Question {
                id,
                text,
                choices,
                fields,
                ..
            } => match &fields[..] {
                [] => Some(wait(WhyKind::Question, text, id, choices)),
                [f] if f.kind != FieldKind::Several => {
                    Some(wait(WhyKind::Question, text, id, &f.choices))
                }
                // It is answered part by part where the session shows.
                all => {
                    let parts = all.iter().filter(|_| all.len() > 1);
                    let parts = parts.map(|f| format!("- {}: {}", f.title, f.about));
                    let parts: Vec<_> = parts
                        .map(|p| p.trim_end_matches([':', ' ']).to_owned())
                        .collect();
                    let text = format!("{text}\n\n{}", parts.join("\n"));
                    Some(wait(WhyKind::Question, text.trim(), id, &[]))
                }
            },
            Event::Settled { id, .. } | Event::Answered { id, .. } => {
                self.settled(|w| w.why.id == *id);
                None
            }
            Event::Idle { .. } | Event::Stopped if main => {
                self.settled(|w| w.session == session);
                None
            }
            Event::Title { text } if main => {
                self.mind_title(session, text);
                None
            }
            _ => None,
        };
        if let Some(why) = asked {
            self.waits.push(Wait {
                session: session.to_owned(),
                why,
            });
            self.intents.news = true;
        }
        if matches!(h.event, Event::ToolEnd { .. } | Event::Idle { .. }) {
            self.mind_laid(session);
        }
        match self.intents.all().of(session).is_some() {
            true => self.mind_intent(session, h),
            false if main => self.mind_landing(session, &h.event),
            false => {}
        }
        // One that works on its intent waits as long as something waits that it handed off.
        let above = self.above(session).pop();
        if let Some(a) = above.filter(|a| self.intents.all().of(a).is_some()) {
            let agent = Some(String::new());
            let event = h.event.clone();
            self.mind_intent(&a, &Happened { agent, event });
        }
    }

    fn settled(&mut self, over: impl Fn(&Wait) -> bool) {
        let before = self.waits.len();
        self.waits.retain(|w| !over(w));
        self.intents.news |= self.waits.len() < before;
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
        self.intents.news = true;
    }

    fn mind_intent(&mut self, id: &str, h: &Happened) {
        let main = h.agent.is_none();
        let Some(i) = self.intents.all().of(id) else {
            return;
        };
        let (over, waited, draft) = (i.is_over(), asks(i.why.as_ref()), i.draft);
        let was_at_work = i.at_work();
        let untouched = i.stage == Stage::Open && i.steps.is_empty();
        let did = i.why.as_ref().filter(|w| w.kind == WhyKind::SaysDone);
        let did = did.map(|w| w.text.clone());
        match &h.event {
            Event::Busy if main => {
                self.intents.wrong.remove(id);
                self.intents.spent.remove(id);
                // Its user wrote to it by hand. If the agent only answers, it stands as it did.
                if !draft && !over && !was_at_work {
                    self.intents.nudged.insert(id.to_owned());
                    if let Some(did) = did {
                        self.intents.said.insert(id.to_owned(), did);
                    } else if untouched {
                        self.intents.only_asked.insert(id.to_owned());
                    }
                    self.intents.set(id, Stage::Working, None);
                }
            }
            Event::Answer { text } if main => {
                self.intents.failing = false;
                self.intents.wrong.remove(id);
                self.intents.last.insert(id.to_owned(), text.clone());
            }
            Event::Error { text, way } if main => {
                // Without a turn there is no end of one to wait for.
                if was_at_work && !self.live.get(id).is_some_and(Live::working) {
                    self.went_wrong(id, text.clone(), *way);
                } else {
                    self.intents
                        .wrong
                        .insert(id.to_owned(), (text.clone(), *way));
                }
            }
            Event::Usage { millicredits, .. } if main => {
                let used = self.intents.count(id, *millicredits);
                let most = self.most_credits.saturating_mul(1000);
                if most > 0 && used >= most && was_at_work && self.intents.all().run {
                    self.out_of_credits();
                }
            }
            Event::Landed { how, .. } if main && how == "credits" => {
                self.intents.spent.insert(id.to_owned());
            }
            Event::Idle { aborted } if main && was_at_work => {
                self.turn_over(id, *aborted);
            }
            Event::Stopped if main && was_at_work && !self.is_stopping() => {
                let later = self.intents.later.iter().any(|l| l.0 == id);
                match self.intents.wrong.remove(id) {
                    _ if later => {}
                    Some((text, way)) => self.went_wrong(id, text, way),
                    None => self.stand_still(id, WhyKind::Stopped, BY_HAND.to_owned()),
                }
            }
            _ => {
                let mut waits = self.waits.iter();
                let first = waits.find(|w| self.has_under(id, once(&w.session)));
                let why = first.map(|w| w.why.clone());
                if was_at_work && (why.is_some() || waited) {
                    let stage = match why {
                        Some(_) => Stage::NeedsYou,
                        None => Stage::Working,
                    };
                    let now = self.intents.all().of(id);
                    if now.is_some_and(|i| (i.stage, &i.why) != (stage, &why)) {
                        self.intents.set(id, stage, why);
                    }
                }
            }
        }
    }

    /// The turn of an item's agent ended.
    fn turn_over(&mut self, id: &str, aborted: bool) {
        let only_asked = self.intents.only_asked.remove(id);
        if let Some(text) = self.intents.said.remove(id) {
            return self.stand_still(id, WhyKind::SaysDone, text);
        }
        if let Some((text, way)) = self.intents.wrong.remove(id) {
            return self.went_wrong(id, text, way);
        }
        if self.intents.spent.remove(id) {
            return self.stand_still(id, WhyKind::Stopped, SPENT.to_owned());
        }
        if aborted {
            return self.stand_still(id, WhyKind::Stopped, BY_HAND.to_owned());
        }
        if self.live.get(id).is_some_and(Live::has_tasks) {
            // It hears when a command in the background ends, and goes on.
            return self.intents.set(id, Stage::Working, None);
        }
        if self.intents.all().holds_others(id) {
            // It goes on once what it laid out under itself is done.
            self.intents.set(id, Stage::Open, None);
            return self.settle_intents();
        }
        let reports = self.live.get(id).is_none_or(|l| l.reports);
        if reports && self.intents.nudged.insert(id.to_owned()) {
            self.intents.set(id, Stage::Working, None);
            return self.say_in(id, NUDGE.to_owned());
        }
        let last = self.intents.last.remove(id).unwrap_or_default();
        if only_asked
            && self
                .intents
                .all()
                .of(id)
                .is_some_and(|i| i.steps.is_empty())
        {
            // Its turn is still to come.
            return self.intents.set(id, Stage::Open, None);
        }
        let kind = if reports {
            WhyKind::Stopped
        } else {
            WhyKind::SaysDone
        };
        self.stand_still(id, kind, last);
    }

    fn went_wrong(&mut self, id: &str, text: String, way: Way) {
        self.stand_still(id, WhyKind::Failed, text.clone());
        let again = std::mem::replace(&mut self.intents.failing, way == Way::Retry);
        if stops_all(way, again) {
            self.pause_intents(text);
        }
    }

    /// The tree and what waits in open sessions, for whoever asks. The rest is read from the files.
    fn seen_intents(&self) -> Task {
        let seen =
            |s: &str| self.is_looked_at(s) || self.above(s).iter().any(|a| self.is_looked_at(a));
        let waits = self.waits.iter().filter(|w| !seen(&w.session));
        let waits = waits.map(|w| {
            let beside = self.live.get(&w.session).and_then(|l| l.beside.clone());
            let main = beside.map_or_else(|| w.session.clone(), |b| b.0);
            Waiting {
                title: first_line(&w.why.text, 200),
                why: w.why.clone(),
                session: w.session.clone(),
                chat: self.title_of(&main),
                review: None,
            }
        });
        Task::Intents {
            inbox: waits.collect(),
            all: self.intents.all().clone(),
        }
    }

    /// Something under one of them came or went.
    pub(crate) fn settle_intents(&mut self) {
        if self.intents.broken().is_some() {
            return;
        }
        let _ = self.intents.change(|t| {
            t.settle(now_ms());
            Ok(())
        });
    }

    /// The user sent comments on what this session's agent did in these checkouts.
    pub(crate) fn told(&mut self, session: &str, roots: &[String]) {
        tree::told(&self.s.home, session, roots);
        self.intents.news = true;
    }

    /// Whether this session has an intent in the tree. One that goes on with it after a rewind takes
    /// its place, with all that stands under it.
    pub(crate) fn has_intent(&mut self, session: &str) -> bool {
        let t = self.intents.all();
        if t.intents.is_empty() || session.is_empty() {
            return false;
        }
        let left = || tree::left_to(&self.s.home, session).into_iter();
        let was = match t.get(session) {
            None => left().find(|l| t.get(l).is_some()),
            Some(_) => None,
        };
        if let Some(was) = was {
            let home = &self.s.home;
            let parent = t.get(&was).map(|i| i.parent.clone()).unwrap_or_default();
            // Where one can't be written it stands where it stood.
            let _ = put_under(home, session, &parent);
            for i in t.under(&was) {
                let _ = put_under(home, &i.id, session);
            }
            self.intents.goes_on_as(&was, session);
            self.intents.refresh();
        }
        self.intents.all().of(session).is_some()
    }
}

/// Fills in what the files of the sessions say: all that waits for the user, the latest first.
pub(crate) fn whole(home: &Path, mut t: Intents, mut inbox: Vec<Waiting>) -> Intents {
    let all = list_sessions(home);
    // Whatever waited in one that a rewind left waits in the one that goes on.
    let left = left_for(&all);
    for s in all.iter().filter(|s| !left.contains_key(&*s.id)) {
        let about = load_about(home, &s.id);
        let own = t.of(&s.id);
        if about.standing == Standing::Archived || own.is_some_and(|i| i.is_over()) {
            continue;
        }
        let one = |title: &str, why: Why| Waiting {
            title: title.to_owned(),
            why,
            session: s.id.clone(),
            chat: s.called(),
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
            if !r.done && !r.told {
                let name = a.name.clone();
                inbox.push(Waiting {
                    review: Some(a),
                    ..one(&name, why)
                });
            }
        }
        if let Some(w) = about.says.filter(|_| own.is_none()) {
            inbox.push(one(&s.called(), *w));
        }
    }
    for i in t
        .intents
        .iter()
        .filter(|i| i.stage == Stage::NeedsYou && !i.archived)
    {
        let Some(w) = i.why.clone().filter(|w| !asks(Some(w))) else {
            continue;
        };
        let reviewed = |o: &Waiting| o.session == i.id && o.review.is_some();
        if w.text == BY_HAND || w.kind == WhyKind::SaysDone && inbox.iter().any(reviewed) {
            continue;
        }
        inbox.push(Waiting {
            title: i.title.clone(),
            why: w,
            session: i.id.clone(),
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
    fn only_what_all_would_meet_stops_all() {
        assert!(stops_all(Way::Login, false) && stops_all(Way::Model, false));
        assert!(!stops_all(Way::Retry, false) && stops_all(Way::Retry, true));
        assert!(!stops_all(Way::None, true) && !stops_all(Way::Compact, true));
    }
}
