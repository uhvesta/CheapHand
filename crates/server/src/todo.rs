//! The todo tree, which the server keeps: what comes in about it, and where it is on disk. Who may
//! do what is for the rules in the protocol to say, and [`run`] has agents work on it.

mod brief;
mod run;
mod tree;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

use cheaphand_core::{Env, Word, intent_of, load_session, now_ms, write_whole};
use cheaphand_protocol::{
    Event, Happened, Mark, OpenSession, Progress, RpcError, TodoChange, TodoItem, TodoNew,
    TodoTree, items_in,
};
use serde_json::{Value, json};

use crate::folder::Chat;
use crate::hub::Hub;
use run::Halt;
use tree::Kept;

#[derive(Default)]
pub(crate) struct Todos {
    kept: Kept,
    at: PathBuf,
    /// Its file can't be read, so nothing is written over it.
    broken: String,
    /// It isn't on disk as it is.
    dirty: bool,
    /// It has to be looked whether another item can be begun.
    stirred: bool,
    /// The environment of the client that let it run.
    env: Env,
    /// Sessions whose turn is being ended, and what for.
    halts: HashMap<String, Halt>,
    /// Sessions in which something went wrong in this turn, and whether another item would do better.
    wrong: HashMap<String, (String, bool)>,
    /// Items that were begun again after their agent failed or went away.
    again: HashSet<u64>,
    /// How many failed one after the other.
    failed: u32,
    /// What is said to items whose session is just closing.
    held: Vec<(u64, String)>,
    /// Chats that were asked for items.
    asked: HashSet<String>,
}

fn bad(why: impl ToString) -> RpcError {
    RpcError::failed(why.to_string())
}

/// Reads the tree. What was at work when the server went away is to be begun again.
fn load(at: &Path) -> Result<Kept, String> {
    let mut k: Kept = match fs::read_to_string(at) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| {
            format!(
                "The todo list can't be read, so it stays as it is: {}: {e}. Put the file right, or take it away, and start the server again.",
                at.display()
            )
        })?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Kept::default(),
        Err(e) => return Err(format!("{} can't be read: {e}.", at.display())),
    };
    k.last = { k.tree.items.iter() }.map(|i| i.id).fold(k.last, u64::max);
    k.tree.pausing = false;
    Ok(k)
}

/// The words of a pinned intent that have a place in an item.
fn from_intent(text: &str) -> (String, String) {
    let mut done = Vec::new();
    let mut notes = Vec::new();
    let mut in_done = false;
    for l in text.lines().map(str::trim) {
        let head = l.split_once(':').map(|(h, t)| {
            let h = h.trim_matches(|c: char| !c.is_alphabetic());
            (h.to_lowercase(), t.trim_start_matches('*').trim())
        });
        match head {
            Some((h, t)) if h == "done when" => {
                in_done = true;
                done.push(t.to_owned());
            }
            Some((h, _)) if ["what", "why", "leave alone"].contains(&h.as_str()) => {
                in_done = false;
                notes.push(l.to_owned());
            }
            _ if in_done => done.push(l.to_owned()),
            _ => notes.push(l.to_owned()),
        }
    }
    let join = |v: Vec<String>| v.join("\n").trim().to_owned();
    (join(done), join(notes))
}

impl Todos {
    pub fn new(home: &Path) -> Self {
        let at = home.join("todo").join("tree.json");
        let mut t = Self {
            at,
            stirred: true,
            ..Self::default()
        };
        match load(&t.at) {
            Ok(k) => t.kept = k,
            Err(why) => t.broken = why,
        }
        t.kept.tree.at_once = t.kept.tree.at_once.max(1);
        t.recover();
        t
    }

    fn fine(&self) -> Result<(), RpcError> {
        if self.broken.is_empty() {
            Ok(())
        } else {
            Err(bad(&self.broken))
        }
    }

    pub fn tree(&self) -> &TodoTree {
        &self.kept.tree
    }

    /// The item whose chat this is.
    pub fn of(&self, session: &str) -> Option<&TodoItem> {
        let mut all = self.kept.tree.items.iter();
        all.find(|i| !session.is_empty() && i.session == session)
    }

    /// Something changed, which is to be written down and told.
    fn touch(&mut self) {
        self.dirty = true;
        self.stirred = true;
    }

    fn write(&self) -> io::Result<()> {
        if let Some(dir) = self.at.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = serde_json::to_string_pretty(&self.kept).unwrap_or_default();
        write_whole(&self.at, &format!("{text}\n"))
    }
}

/// What a client gives with a call.
fn read<T: serde::de::DeserializeOwned>(method: &str, v: Value) -> Result<T, RpcError> {
    serde_json::from_value(v).map_err(|e| RpcError::bad(format!("todo.{method}: {e}.")))
}

impl Hub {
    /// Does what a client wants of the tree, and answers with how it is then.
    pub(crate) fn in_todo(
        &mut self,
        peer: u64,
        name: &str,
        mut p: Value,
    ) -> Result<Value, RpcError> {
        if name == "propose" {
            let session = p["session"].as_str().unwrap_or_default().to_owned();
            return self.propose(peer, &session);
        }
        self.todo.fine()?;
        let id = p["id"].as_u64().unwrap_or(0);
        match name {
            "read" => self.reads_todo(peer),
            "change" => {
                let c = read(name, p["change"].take())?;
                self.change_todo(c)?;
            }
            "run" => {
                let env: Env = match p["env"].take() {
                    Value::Null => Env::default(),
                    v => read(name, v)?,
                };
                self.run_todo(&p, env)?;
            }
            "say" => {
                let text = p["text"].as_str().unwrap_or_default().trim().to_owned();
                self.say_todo(peer, id, &text)?;
            }
            _ => {
                return Err(RpcError {
                    code: RpcError::NO_METHOD,
                    message: format!("There is no method todo.{name}."),
                });
            }
        }
        self.todo_round();
        Ok(serde_json::to_value(self.todo.tree()).unwrap_or_default())
    }

    fn change_todo(&mut self, c: TodoChange) -> Result<(), RpcError> {
        let now = now_ms();
        let was = self.todo.kept.tree.clone();
        let from = match &c {
            TodoChange::Add { session, .. } => session.clone(),
            TodoChange::Adopt {
                session,
                parent,
                mark,
            } => {
                self.adopt(session, *parent, *mark)?;
                String::new()
            }
            _ => String::new(),
        };
        // One that writes no items says that nothing of the proposal is wanted.
        if !matches!(&c, TodoChange::Add { items, .. } if items.is_empty()) {
            self.todo.kept.change(c, now).map_err(bad)?;
        }
        self.todo.kept.settle(now);
        if !from.is_empty() && self.live.contains_key(&from) {
            let none = Event::Proposed {
                parent: 0,
                items: Vec::new(),
            };
            self.add_to(&from, none);
        }
        if self.todo.kept.tree != was {
            self.todo.touch();
            self.follow_change(&was);
        }
        Ok(())
    }

    /// Lets the agents go whose item isn't theirs to work on any more, and tells the others what
    /// changed for them.
    fn follow_change(&mut self, was: &TodoTree) {
        let at_it = |i: &&TodoItem| matches!(i.progress, Progress::Working | Progress::NeedsYou);
        for i in was.items.iter().filter(at_it) {
            let now = self.todo.kept.tree.get(i.id);
            if now.as_ref().is_some_and(at_it) {
                if let Some(text) = brief::news(was, &self.todo.kept.tree, i.id)
                    && let Some(l) = self.live.get(&i.session)
                {
                    let _ = l.words.send(Word::Heard { text });
                }
            } else {
                self.halt(&i.session, Halt::Over);
            }
        }
        let shown = |t: &TodoTree| -> Vec<(String, bool)> {
            let of = t.items.iter().filter(|i| !i.session.is_empty());
            of.map(|i| (i.session.clone(), i.shown)).collect()
        };
        if shown(was) != shown(&self.todo.kept.tree) {
            self.announce();
        }
    }

    fn adopt(&mut self, session: &str, parent: u64, mark: Option<Mark>) -> Result<(), RpcError> {
        if let Some(i) = self.todo.of(session) {
            return Err(bad(format!(
                "This chat belongs to \"{}\" in the list already.",
                i.title
            )));
        }
        let home = &self.s.home;
        let saved = load_session(home, session);
        let live = self.live.get(session);
        if live.is_some_and(|l| l.beside.is_some())
            || saved.as_ref().is_some_and(|s| s.origin.is_beside())
        {
            return Err(bad(
                "A chat beside a session can't be an item. Add the session.",
            ));
        }
        let cwd = live.map(|l| l.cwd.clone());
        let cwd = cwd.or_else(|| saved.as_ref().map(|s| s.cwd.display().to_string()));
        let cwd = cwd.ok_or_else(|| bad(format!("There is no session {session}.")))?;
        let title = live.map(crate::live::Live::title).unwrap_or_default();
        let title = if title.is_empty() {
            saved.map(|s| s.called()).unwrap_or_default()
        } else {
            title
        };
        let (done_when, notes) = from_intent(&intent_of(home, session));
        let new = TodoNew {
            title: if title.is_empty() {
                "New item".to_owned()
            } else {
                title
            },
            // One that an agent takes has to say when it is done.
            mark: mark.unwrap_or(if done_when.is_empty() {
                Mark::Draft
            } else {
                Mark::Ready
            }),
            done_when,
            notes,
            items: Vec::new(),
        };
        let k = &mut self.todo.kept;
        let end = match parent {
            0 => k.tree.items.len(),
            p => k.tree.span(p).map_or(0, |s| s.end),
        };
        let id = k.add(parent, end, vec![new], 0, now_ms()).map_err(bad)?;
        let i = k.item(id).map_err(bad)?;
        // Its agent knows what it is about, and the item stays a session that the user began.
        (i.session, i.folder, i.shown) = (session.to_owned(), cwd, true);
        Ok(())
    }

    /// Has the agent of a chat write down what came of it as items.
    fn propose(&mut self, peer: u64, session: &str) -> Result<Value, RpcError> {
        let open = self.live.get_mut(session).filter(|l| l.open());
        let l = open.ok_or_else(|| bad(format!("The session {session} isn't open.")))?;
        l.give(
            peer,
            cheaphand_protocol::Command::Prompt {
                text: brief::propose(),
                queue: true,
            },
        );
        self.todo.asked.insert(session.to_owned());
        Ok(json!({}))
    }

    /// An answer in a chat that items can come from: where they would go.
    fn proposes_into(&self, session: &str) -> Option<u64> {
        let item = |s: &str| self.todo.of(s).map(|i| i.id);
        let beside = self.live.get(session).and_then(|l| l.beside.as_ref());
        let into = item(session).or_else(|| beside.and_then(|b| item(&b.0)));
        into.or_else(|| self.todo.asked.contains(session).then_some(0))
    }

    /// Finds items in what an agent says.
    pub(crate) fn mind_proposal(&mut self, session: &str, h: &Happened) {
        let Event::Answer { text, .. } = &h.event else {
            return;
        };
        if h.agent.is_none()
            && text.contains("todo")
            && let Some(parent) = self.proposes_into(session)
            && let Some(items) = items_in(text)
        {
            self.add_to(session, Event::Proposed { parent, items });
        }
    }

    /// Something that happens in a session by the server's hand.
    fn add_to(&mut self, session: &str, e: Event) {
        let h = Happened::from(e);
        if let Some(l) = self.live.get_mut(session) {
            l.remember(&h);
        }
        self.publish(session, &h);
    }

    /// Whoever opens an item gets its chat: the one there is, or a new one in a folder of its own.
    pub(crate) fn open_item(&mut self, mut o: OpenSession) -> Result<OpenSession, RpcError> {
        if o.todo == 0 {
            return Ok(o);
        }
        self.todo.fine()?;
        let i = self.todo.tree().get(o.todo).cloned();
        let i = i.ok_or_else(|| bad("That item is gone."))?;
        if self.knows(&i.session) {
            o.resume = i.session;
        } else {
            let at = self.folder_of_item(o.todo)?;
            (o.resume, o.cwd) = (String::new(), at.display().to_string());
        }
        Ok(o)
    }

    fn knows(&self, session: &str) -> bool {
        !session.is_empty()
            && (self.live.contains_key(session)
                || load_session(&self.s.home, session).is_some_and(|s| s.damaged.is_none()))
    }

    /// The session is the item's from now on.
    pub(crate) fn has_chat(&mut self, id: u64, session: &str) {
        if let Ok(i) = self.todo.kept.item(id)
            && i.session != session
        {
            session.clone_into(&mut i.session);
            i.told = false;
            self.todo.touch();
        }
    }

    /// The sessions that are chats of items. They are only in the list of sessions where somebody
    /// wants that.
    pub(crate) fn item_chats(&self, all: bool) -> Vec<Chat> {
        let items = self.todo.tree().items.iter();
        let chat = |i: &TodoItem| Chat {
            session: i.session.clone(),
            item: i.id,
            listed: all || i.shown,
        };
        items.filter(|i| !i.session.is_empty()).map(chat).collect()
    }

    /// What a session is told before its first message, and what it is called, as the chat of an
    /// item.
    pub(crate) fn words_for_chat(&self, id: u64) -> Option<(String, String)> {
        let t = self.todo.tree();
        t.get(id).map(|i| (i.title.clone(), brief::chat(t, id)))
    }
}

#[cfg(test)]
mod tests;
