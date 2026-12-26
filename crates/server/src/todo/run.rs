//! Has agents work on the items that can be worked on, one after the other in the person's order,
//! for as long as it is let run. What happens in their sessions says how the items stand.

use std::fs;
use std::path::PathBuf;

use cheaphand_core::{Env, Start, now_ms, space_at, text::cut};
use cheaphand_protocol::{
    Act, Actor, AskKind, Command, Event, Happened, Progress, RpcError, TodoAsk, TodoTree, Way,
};
use serde_json::Value;

use super::{Hub, Todos, bad, brief};

/// How much of an agent's last answer stands beside its item.
const LAST_WORDS: usize = 300;

/// So many items that fail one after the other are nothing that the items can help.
const TOO_MANY: u32 = 2;

/// Why the turn of an item's agent is ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Halt {
    /// It goes on when its turn comes.
    PutOff,
    /// The person stopped this one, and says how it goes on.
    Stopped,
    /// The item isn't to be worked on any more.
    Over,
}

/// A name for a folder: `5-coupon-codes`.
fn slug(id: u64, title: &str) -> String {
    let words = title.split(|c: char| !c.is_ascii_alphanumeric());
    let mut name = id.to_string();
    for w in words.filter(|w| !w.is_empty()) {
        if name.len() + w.len() > 40 {
            break;
        }
        name.push('-');
        name.push_str(&w.to_ascii_lowercase());
    }
    name
}

/// Where an item's folder is: in that of the item it is in.
fn folder_name(t: &TodoTree, id: u64) -> String {
    let mut all: Vec<_> = t.above(id).map(|i| slug(i.id, &i.title)).collect();
    all.reverse();
    all.extend(t.get(id).map(|i| slug(i.id, &i.title)));
    all.join("/")
}

impl Todos {
    /// What was at work when the server went away is begun again.
    pub(super) fn recover(&mut self) {
        let now = now_ms();
        for i in &mut self.kept.tree.items {
            let live = i.ask.as_mut().filter(|a| !a.id.is_empty());
            let permit = live.as_ref().is_some_and(|a| a.kind == AskKind::Permission);
            if let Some(a) = live {
                // Nobody waits for the answer any more, but the question is still there.
                a.id.clear();
            }
            if i.progress == Progress::Working || i.progress == Progress::NeedsYou && permit {
                (i.progress, i.ask, i.changed) = (Progress::Open, None, now);
                self.dirty = true;
            }
        }
    }

    fn stop_running(&mut self, why: &str) {
        let t = &mut self.kept.tree;
        (t.running, t.pausing) = (false, false);
        why.clone_into(&mut t.why);
        self.touch();
    }

    fn step(&mut self, act: Act, id: u64) {
        // What can't be done to it any more was done by the person in the meantime.
        let _ = self.kept.step(Actor::Harness, act, id, now_ms());
        self.kept.settle(now_ms());
        self.touch();
    }

    fn ask(&mut self, id: u64, ask: TodoAsk) {
        let _ = self.kept.ask(id, Actor::Harness, ask, now_ms());
        self.touch();
    }

    fn stopped(&mut self, id: u64, text: String) {
        self.ask(
            id,
            TodoAsk {
                kind: AskKind::Stopped,
                text,
                ..TodoAsk::default()
            },
        );
    }
}

/// What a permission is asked for, in a line.
fn permission(tool: &str, detail: &str) -> String {
    let detail = cheaphand_core::text::first_line(detail, LAST_WORDS);
    match tool {
        "bash" | "!" => format!("May it run this? {detail}"),
        _ => format!("May it use {tool}? {detail}"),
    }
}

impl Hub {
    /// The folder of an item, which is made if it isn't there.
    pub(super) fn folder_of_item(&mut self, id: u64) -> Result<PathBuf, RpcError> {
        let t = self.todo.tree();
        let known = t.get(id).map(|i| i.folder.clone()).unwrap_or_default();
        let at = if known.is_empty() {
            space_at(&self.s.home, &folder_name(t, id))
        } else {
            PathBuf::from(&known)
        };
        let ours = at.starts_with(space_at(&self.s.home, ""));
        if ours || known.is_empty() {
            fs::create_dir_all(&at)
                .map_err(|e| bad(format!("There can't be a folder {}: {e}.", at.display())))?;
        } else if !at.is_dir() {
            return Err(bad(format!("The folder {} is gone.", at.display())));
        }
        if known.is_empty()
            && let Ok(i) = self.todo.kept.item(id)
        {
            i.folder = at.display().to_string();
            self.todo.touch();
        }
        Ok(at)
    }

    /// Ends the turn of an item's session, or its session if that has nothing to do.
    pub(super) fn halt(&mut self, session: &str, why: Halt) {
        if let Some(l) = self
            .live
            .get_mut(session)
            .filter(|l| l.open() && l.working())
        {
            self.todo.halts.insert(session.to_owned(), why);
            l.give(0, Command::Abort);
        }
    }

    pub(super) fn run_todo(&mut self, p: &Value, env: Env) -> Result<(), RpcError> {
        if !env.is_empty() {
            self.todo.env = env;
        }
        if let Some(n) = p["at_once"].as_u64() {
            self.todo.kept.tree.at_once = n.max(1);
            self.todo.touch();
        }
        let item = p["item"].as_u64().unwrap_or(0);
        match (p["on"].as_bool(), item) {
            (None, _) => {}
            (Some(true), 0) => {
                let t = &mut self.todo.kept.tree;
                (t.running, t.pausing) = (true, false);
                t.why.clear();
                self.todo.failed = 0;
                self.todo.touch();
                self.todo.halts.retain(|_, h| *h != Halt::PutOff);
            }
            (Some(true), id) => {
                let t = self.todo.tree();
                t.may(Actor::Person, Act::Begin, id).map_err(bad)?;
                let i = t.get(id).ok_or_else(|| bad("That item is gone."))?;
                if i.progress == Progress::Working {
                    return Ok(());
                }
                if let Some(why) = t.held_back(id).filter(|w| !w.is_empty()) {
                    return Err(bad(format!("It isn't begun yet: {why}.")));
                }
                self.todo.again.remove(&id);
                self.begin_item(id, None);
            }
            (Some(false), 0) => {
                let at_it = self.todo.tree().working() > 0;
                let t = &mut self.todo.kept.tree;
                let now = p["now"] == true || t.pausing;
                (t.running, t.pausing) = (false, at_it);
                t.why.clear();
                self.todo.touch();
                if now {
                    self.put_off_all();
                }
            }
            (Some(false), id) => {
                let i = self.todo.tree().get(id);
                let i = i.ok_or_else(|| bad("That item is gone."))?;
                if i.progress != Progress::Working {
                    return Err(bad("No agent is at work on it."));
                }
                let session = i.session.clone();
                self.halt(&session, Halt::Stopped);
            }
        }
        Ok(())
    }

    fn put_off_all(&mut self) {
        let items = self.todo.tree().items.iter();
        let at_work = items.filter(|i| i.progress == Progress::Working);
        for (id, s) in at_work
            .map(|i| (i.id, i.session.clone()))
            .collect::<Vec<_>>()
        {
            if self.live.get(&s).is_some_and(|l| l.open()) {
                self.halt(&s, Halt::PutOff);
            } else {
                // Its session is just closing, to be opened again.
                self.todo.held.retain(|h| h.0 != id);
                self.todo.step(Act::PutOff, id);
            }
        }
    }

    /// The person says something to an item: an answer, or what else its agent is to know.
    pub(super) fn say_todo(&mut self, peer: u64, id: u64, text: &str) -> Result<(), RpcError> {
        if text.is_empty() {
            return Err(RpcError::bad("\"text\" is missing."));
        }
        let i = self.todo.tree().get(id).cloned();
        let i = i.ok_or_else(|| bad("That item is gone."))?;
        let open = self.live.get_mut(&i.session).filter(|l| l.open());
        let ask = i.ask.clone().unwrap_or_default();
        match i.progress {
            Progress::NeedsYou if ask.kind == AskKind::Permission => {
                return Err(bad("It waits to hear whether it may do that: yes or no."));
            }
            Progress::NeedsYou if !ask.id.is_empty() && open.is_some() => {
                if let Some(l) = open {
                    let c = Command::Reply {
                        id: ask.id,
                        text: text.to_owned(),
                    };
                    l.give(peer, c);
                }
            }
            Progress::Working if open.is_some() => {
                if let Some(l) = open {
                    l.give(
                        peer,
                        Command::Prompt {
                            text: text.to_owned(),
                            queue: false,
                        },
                    );
                }
            }
            Progress::NeedsYou if self.todo.tree().children(id).next().is_none() => {
                let words = match ask.kind {
                    AskKind::Question => format!("You asked: {}\n\nMy answer: {text}", ask.text),
                    _ => text.to_owned(),
                };
                self.begin_item(id, Some(words));
            }
            _ if self.todo.tree().held_back(id).is_none() => {
                self.begin_item(id, Some(text.to_owned()));
            }
            _ => {
                return Err(bad(
                    "No agent is at work on it. Open its chat to talk about it.",
                ));
            }
        }
        Ok(())
    }

    /// Lets an agent begin an item, or go on with it, and tells it `words`.
    fn begin_item(&mut self, id: u64, words: Option<String>) {
        if let Err(e) = self.try_item(id, words) {
            self.todo.step(Act::Begin, id);
            self.todo.stopped(id, e.message);
        }
    }

    fn try_item(&mut self, id: u64, words: Option<String>) -> Result<(), RpcError> {
        let i = self.todo.tree().get(id).cloned();
        let i = i.ok_or_else(|| bad("That item is gone."))?;
        if let Some(l) = self.live.get_mut(&i.session) {
            if l.open() && !l.has_todo && !l.working() {
                // It was opened before it was an item, so its agent has no way to say how it stands.
                self.publish(&i.session, &Event::Stopped.into());
                if let Some(l) = self.live.get_mut(&i.session) {
                    l.commands = None;
                }
            }
            if self.live.get(&i.session).is_some_and(|l| !l.open()) {
                self.todo.step(Act::Begin, id);
                self.todo.held.push((id, words.unwrap_or_default()));
                return Ok(());
            }
        }
        let cwd = self.folder_of_item(id)?;
        let session = if self.live.contains_key(&i.session) {
            i.session.clone()
        } else {
            let known = self.knows(&i.session);
            let env = if self.todo.env.is_empty() {
                &self.env
            } else {
                &self.todo.env
            };
            let (title, hears) = if known {
                Default::default()
            } else {
                (i.title.clone(), brief::HOW.to_owned())
            };
            let mut env = env.clone();
            let home = self.s.home.display().to_string();
            env.insert("CHEAPHAND_HOME".to_owned(), home);
            self.launch(Start {
                env,
                cwd,
                title,
                hears,
                resume: if known {
                    i.session.clone()
                } else {
                    String::new()
                },
                sessions: true,
                todo: true,
                ..Start::default()
            })?
        };
        self.has_chat(id, &session);
        let first = !self.todo.tree().get(id).is_some_and(|i| i.told);
        let mut text = Vec::new();
        if first {
            text.push(brief::brief(self.todo.tree(), id));
            if i.session == session {
                text.push(brief::HOW.to_owned());
            }
        }
        text.extend(words.filter(|w| !w.is_empty()));
        if text.is_empty() {
            text.push(brief::GO_ON.to_owned());
        }
        self.todo.wrong.remove(&session);
        self.todo.step(Act::Begin, id);
        if let Some(l) = self.live.get_mut(&session) {
            // It has something to do, so it isn't let go of before it gets to it.
            l.told();
            l.give(
                0,
                Command::Prompt {
                    text: text.join("\n\n"),
                    queue: false,
                },
            );
        }
        self.announce();
        Ok(())
    }

    /// Takes in what happens in the session of an item.
    pub(crate) fn mind_todo(&mut self, session: &str, h: &Happened) {
        if self.is_stopping() {
            return;
        }
        let Some(i) = self.todo.of(session) else {
            return;
        };
        let (id, at, ask) = (i.id, i.progress, i.ask.clone().unwrap_or_default());
        let main = h.agent.is_none();
        // Before that the message may be lost with the session, and it is told again.
        if main
            && at == Progress::Working
            && matches!(h.event, Event::ToolEnd { .. } | Event::Answer { .. })
            && let Ok(i) = self.todo.kept.item(id)
            && !i.told
        {
            i.told = true;
            self.todo.touch();
        }
        let at_it = matches!(at, Progress::Working | Progress::NeedsYou);
        match &h.event {
            Event::Moved { to, how, .. } if main && how != "fork" => {
                if let Ok(i) = self.todo.kept.item(id) {
                    i.session.clone_from(to);
                    self.todo.touch();
                }
            }
            Event::Permission {
                id: call,
                tool,
                detail,
                ..
            } if at_it => self.todo.ask(
                id,
                TodoAsk {
                    kind: AskKind::Permission,
                    id: call.clone(),
                    text: permission(tool, detail),
                    choices: Vec::new(),
                },
            ),
            Event::Question {
                id: call,
                text,
                choices,
            } if at_it => self.todo.ask(
                id,
                TodoAsk {
                    kind: AskKind::Question,
                    id: call.clone(),
                    text: text.clone(),
                    choices: choices.iter().map(|c| c.label.clone()).collect(),
                },
            ),
            Event::Settled { id: call, .. } | Event::Answered { id: call, .. }
                if !call.is_empty() && ask.id == *call =>
            {
                self.todo.step(Act::Begin, id);
            }
            // It was stopped before it had begun, when there was nothing to end yet.
            Event::Busy | Event::ToolStart { .. }
                if main && self.todo.halts.contains_key(session) =>
            {
                if let Some(l) = self.live.get_mut(session) {
                    l.give(0, Command::Abort);
                }
            }
            // The person writes to one that waited for them.
            Event::Busy if main && at == Progress::NeedsYou && ask.id.is_empty() => {
                self.todo.step(Act::Begin, id);
            }
            Event::ToolEnd { .. } if main => {
                self.todo.failed = 0;
                self.todo.again.remove(&id);
                if self.todo.tree().pausing && at == Progress::Working {
                    self.halt(session, Halt::PutOff);
                }
            }
            Event::Error { text, way } if main && *way != Way::None => {
                let ours = matches!(way, Way::Compact);
                self.todo
                    .wrong
                    .insert(session.to_owned(), (text.clone(), ours));
                if matches!(way, Way::Login | Way::Model) {
                    // No other item would get further.
                    self.todo.failed = TOO_MANY;
                    self.todo.again.insert(id);
                }
            }
            Event::Idle { aborted } if main => self.turn_over(id, session, at, *aborted),
            _ => {}
        }
    }

    fn turn_over(&mut self, id: u64, session: &str, at: Progress, aborted: bool) {
        let halt = self.todo.halts.remove(session);
        let wrong = self.todo.wrong.remove(session);
        if at != Progress::Working {
            return;
        }
        match (halt, wrong) {
            (Some(Halt::PutOff), _) => self.todo.step(Act::PutOff, id),
            (None, Some((text, ours))) if !aborted => self.failed(id, session, &text, ours),
            _ if aborted => self.todo.stopped(id, "You stopped it.".to_owned()),
            _ => {
                let last = self.live.get(session).and_then(|l| l.last_answer());
                let last = last.map(|t| cut(t.trim(), LAST_WORDS));
                let text = last.filter(|t| !t.is_empty());
                let text = text.unwrap_or_else(|| "It ended without a word.".to_owned());
                self.todo.stopped(id, text);
            }
        }
    }

    /// It is tried once more. If that fails too the next one is begun, unless that would be no
    /// better.
    fn failed(&mut self, id: u64, session: &str, text: &str, ours: bool) {
        if !ours
            && self.todo.again.insert(id)
            && let Some(l) = self.live.get_mut(session).filter(|l| l.open())
        {
            l.told();
            return l.give(0, Command::Retry);
        }
        self.todo.again.remove(&id);
        self.todo.failed += 1;
        let line = text.lines().next().unwrap_or_default();
        if self.todo.failed >= TOO_MANY && !ours {
            self.todo.step(Act::PutOff, id);
            self.todo.stop_running(line);
        } else {
            self.todo.stopped(id, line.to_owned());
        }
    }

    /// The session of an item is over. If it was at work it didn't get to say so.
    pub(crate) fn mind_end(&mut self, session: &str) {
        self.todo.halts.remove(session);
        self.todo.asked.remove(session);
        let wrong = self.todo.wrong.remove(session);
        self.todo.stirred = true;
        if self.is_stopping() {
            return;
        }
        let Some(i) = self.todo.of(session) else {
            return;
        };
        let id = i.id;
        if let Some(at) = self.todo.held.iter().position(|h| h.0 == id) {
            let (_, words) = self.todo.held.remove(at);
            return self.begin_item(id, Some(words));
        }
        let waits = i.ask.as_ref().is_some_and(|a| !a.id.is_empty());
        if i.progress != Progress::Working && !(i.progress == Progress::NeedsYou && waits) {
            return;
        }
        self.todo.step(Act::Begin, id);
        if self.todo.again.insert(id) {
            return self.begin_item(id, None);
        }
        let why = wrong.map(|w| w.0);
        let why = why.unwrap_or_else(|| "Its session ended by itself, twice.".to_owned());
        self.todo.again.remove(&id);
        self.todo.failed += 1;
        let line = why.lines().next().unwrap_or_default().to_owned();
        if self.todo.failed >= TOO_MANY {
            self.todo.step(Act::PutOff, id);
            self.todo.stop_running(&line);
        } else {
            self.todo.stopped(id, line);
        }
    }

    /// Begins what can be begun, writes the tree down if it changed, and tells those who read it.
    pub(crate) fn todo_round(&mut self) {
        if !std::mem::take(&mut self.todo.stirred) || !self.todo.broken.is_empty() {
            return;
        }
        let most = self.todo.tree().items.len();
        for _ in 0..=most {
            let t = self.todo.tree();
            let room = (t.working() as u64) < t.at_once;
            let Some(id) = t.first().filter(|_| t.running && room) else {
                break;
            };
            self.begin_item(id, None);
        }
        let t = self.todo.tree();
        let (next, pausing) = (t.first().unwrap_or(0), t.pausing && t.working() > 0);
        if (next, pausing) != (t.next, t.pausing) {
            let t = &mut self.todo.kept.tree;
            (t.next, t.pausing) = (next, pausing);
            self.todo.dirty = true;
        }
        self.todo.stirred = false;
        if !std::mem::take(&mut self.todo.dirty) {
            return;
        }
        self.todo.kept.tree.rev += 1;
        if let Err(e) = self.todo.write() {
            let t = &mut self.todo.kept.tree;
            t.running = false;
            t.why = format!("The list can't be written down: {e}.");
            // Until it can, it is only here.
            self.todo.dirty = true;
        }
        self.tell_todo();
    }

    /// What an agent says of its item.
    pub(crate) fn todo_call(
        &mut self,
        session: &str,
        c: cheaphand_core::TodoCall,
    ) -> Result<String, RpcError> {
        self.todo.fine()?;
        let id = self.todo.of(session).map(|i| i.id);
        let id = id.ok_or_else(|| {
            bad("This session is no item of the list any more. Tell the user in your answer.")
        })?;
        let said = self.todo.kept.call(id, c, now_ms()).map_err(bad);
        self.todo.touch();
        said
    }
}
