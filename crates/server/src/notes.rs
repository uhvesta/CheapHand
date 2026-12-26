//! Comments on lines of the changes: they are kept with the session, go to its agent, and take in
//! what it answers.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_core::{Config, Place, change_near, load_session, now_ms, session_dir};
use cheaphand_protocol::{
    Command, Event, Happened, NoteChange, PullNote, RpcError, Said, Side, Spot, Stands, Thread,
    note_ids, note_message, read_answers, read_notes,
};
use serde_json::{Value, json};

use crate::files;
use crate::hub::Hub;
use crate::live::Live;

pub(crate) mod rb;

/// The comments of a session.
#[derive(Default)]
pub(crate) struct Notes {
    /// Where the files are that no checkout is named for.
    root: PathBuf,
    threads: Vec<Thread>,
    /// The files of those that were sent, as they were then, and how much had been said.
    were: HashMap<u64, (String, usize)>,
    /// Those that the agent's conversation has.
    came: HashSet<u64>,
    /// What the agent said last in its turn.
    last: String,
    /// The comments from review-base that the agent was given, and how much was said then.
    handed: HashMap<u64, usize>,
    /// The checkouts in which it answered some, until somebody asks.
    answered: HashSet<String>,
}

pub(crate) fn path(home: &Path, session: &str) -> PathBuf {
    session_dir(home, session).join("notes.json")
}

impl Notes {
    fn load(home: &Path, session: &str, root: PathBuf) -> Self {
        let kept = fs::read(path(home, session)).unwrap_or_default();
        let mut threads: Vec<Thread> = serde_json::from_slice(&kept).unwrap_or_default();
        // The turn that had them ended with the server.
        for t in &mut threads {
            if t.stands == Stands::Sent {
                t.stands = Stands::Open;
            }
            back(t);
        }
        Self {
            root,
            threads,
            ..Self::default()
        }
    }

    fn text_of(&self, t: &Thread) -> Option<String> {
        let root = if t.root.is_empty() {
            self.root.display().to_string()
        } else {
            t.root.clone()
        };
        let f = files::read(&root, &t.at.file).ok()?;
        (!f.gone).then_some(f.text)
    }

    /// Puts each comment where its line is now. Whether one moved.
    fn follow(&mut self) -> bool {
        let mut texts: HashMap<(String, String), Option<String>> = HashMap::new();
        let mut moved = false;
        for i in 0..self.threads.len() {
            let t = &self.threads[i];
            if t.at.side == Side::Old || t.stands == Stands::Resolved || t.at.file.is_empty() {
                continue;
            }
            let key = (t.root.clone(), t.at.file.clone());
            if !texts.contains_key(&key) {
                texts.insert(key.clone(), self.text_of(t));
            }
            let text = texts[&key].as_deref().unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            let t = &mut self.threads[i];
            let was = (t.at.line, t.gone);
            match place(&lines, t) {
                Some(at) => {
                    let by = at as i64 + 1 - i64::from(t.at.line);
                    (t.at.line, t.gone) = (at as u32 + 1, false);
                    if lines[at] == t.code {
                        around(&lines, at, t);
                    }
                    // What was changed for it moves along, as near as can be told.
                    for c in t.said.iter_mut().filter_map(|s| s.changed.as_mut()) {
                        c.line = (i64::from(c.line) + by).clamp(1, lines.len() as i64) as u32;
                    }
                }
                None => {
                    t.gone = true;
                    t.at.line = t.at.line.clamp(1, lines.len().max(1) as u32);
                }
            }
            moved |= was != (t.at.line, t.gone);
        }
        moved
    }

    fn find(&mut self, id: u64) -> Result<&mut Thread, RpcError> {
        let t = self.threads.iter_mut().find(|t| t.id == id);
        t.ok_or_else(|| RpcError::failed("That comment is gone."))
    }

    /// Does what somebody wants, and gives the comment that they said something in. `to` is the kind
    /// of chat that it is for, or nothing for the session's agent.
    fn change(&mut self, c: NoteChange, to: &str) -> Result<Option<u64>, RpcError> {
        let said = |text: String| -> Result<Said, RpcError> {
            let text = text.trim().to_owned();
            if text.is_empty() {
                return Err(RpcError::bad("There is nothing in the comment."));
            }
            Ok(Said {
                text,
                at: now_ms(),
                ..Said::default()
            })
        };
        match c {
            NoteChange::Add {
                root,
                at,
                code,
                text,
            } => {
                let mut t = Thread {
                    id: self.threads.iter().map(|t| t.id).max().unwrap_or(0) + 1,
                    root,
                    at,
                    code,
                    said: vec![said(text)?],
                    ..Thread::default()
                };
                turn_to(&mut t, to);
                let id = t.id;
                if t.at.side == Side::New
                    && let Some(text) = self.text_of(&t)
                {
                    let lines: Vec<&str> = text.lines().collect();
                    if let Some(at) = place(&lines, &t) {
                        t.at.line = at as u32 + 1;
                        around(&lines, at, &mut t);
                    }
                }
                self.threads.push(t);
                return Ok(Some(id));
            }
            NoteChange::Reply { id, text } => {
                let said = said(text)?;
                let t = self.find(id)?;
                t.said.push(said);
                turn_to(t, to);
                t.stands = Stands::Unsent;
                return Ok(Some(id));
            }
            NoteChange::Resolve { id, on } => {
                let t = self.find(id)?;
                t.stands = match on {
                    true => Stands::Resolved,
                    false if t.said.last().is_some_and(|s| s.agent) => Stands::Answered,
                    false => Stands::Open,
                };
            }
            NoteChange::Remove { id } => {
                let t = self.find(id)?;
                if t.stands != Stands::Unsent {
                    return Err(RpcError::failed("It was sent already."));
                }
                let all = t.said.len();
                let own: Vec<bool> = waiting(t).map(|s| !s.rb).collect();
                let mut own = own.into_iter();
                // What was said before it stays, and what was asked of others.
                let mut i = 0;
                let from = answered_to(t);
                t.said.retain(|s| {
                    i += 1;
                    i <= from || s.agent || !s.by.is_empty() || !own.next().unwrap_or(true)
                });
                if all == t.said.len() {
                    return Err(RpcError::failed(
                        "It was made in review-base. Delete or resolve it there.",
                    ));
                }
                if t.said.last().is_none_or(|s| s.agent) {
                    t.stands = Stands::Answered;
                }
                self.threads.retain(|t| !t.said.is_empty());
            }
        }
        Ok(None)
    }

    /// The comment is on its way to the chat of a kind that it is with.
    pub(crate) fn asked(&mut self, id: u64, chat: &str) {
        if let Ok(t) = self.find(id) {
            t.stands = Stands::Sent;
            chat.clone_into(&mut t.chat);
        }
    }

    /// Takes in what that chat answered.
    pub(crate) fn told(&mut self, id: u64, by: &str, text: String) {
        let at = self.were.get(&id).map(|w| w.1);
        let Ok(t) = self.find(id) else { return };
        t.said.push(Said {
            agent: true,
            by: by.to_owned(),
            text,
            at: now_ms(),
            ..Said::default()
        });
        if t.with != by {
            return;
        }
        t.stands = Stands::Answered;
        back(t);
        // The session's agent has it as well, and may still answer.
        if at.is_some_and(|at| t.said.get(at - 1).is_some_and(|s| !s.agent)) {
            t.with.clear();
            t.stands = Stands::Sent;
        }
    }

    pub(crate) fn thread(&self, id: u64) -> Option<&Thread> {
        self.threads.iter().find(|t| t.id == id)
    }

    /// The message with all that waits, or only these. They count as sent from then on.
    fn send(&mut self, only: Option<&[u64]>) -> Result<(String, Vec<u64>), RpcError> {
        self.follow();
        let waits = |t: &&Thread| match only {
            Some(ids) => ids.contains(&t.id) && t.stands != Stands::Sent,
            None => t.stands == Stands::Unsent,
        };

        let all: Vec<&Thread> = self.threads.iter().filter(waits).collect();
        if all.is_empty() {
            return Err(RpcError::failed("There is no comment to send."));
        }
        let ids: Vec<u64> = all.iter().map(|t| t.id).collect();
        Ok((note_message(&all), ids))
    }

    fn sent(&mut self, ids: &[u64]) {
        for i in 0..self.threads.len() {
            if ids.contains(&self.threads[i].id) {
                let text = self.text_of(&self.threads[i]).unwrap_or_default();
                let t = &mut self.threads[i];
                t.stands = Stands::Sent;
                self.were.insert(t.id, (text, t.said.len()));
            }
        }
    }

    /// Takes in what the agent wrote. Whether some of it was an answer.
    fn heard(&mut self, text: &str) -> bool {
        text.clone_into(&mut self.last);
        // One that was answered in this turn may be answered again.
        let ids: Vec<u64> = self.were.keys().copied().collect();
        let (_, answers) = read_answers(text, &ids);
        let any = !answers.is_empty();
        if any {
            self.follow();
        }
        for (id, text) in answers {
            self.answer(id, text);
        }
        any
    }

    fn answer(&mut self, id: u64, text: String) {
        let changed = self.changed(id);
        let Some((_, at)) = self.were.get_mut(&id) else {
            return;
        };
        let Some(t) = self.threads.iter_mut().find(|t| t.id == id) else {
            return;
        };
        // What its writer said since then comes after it, and still waits.
        *at = (*at).min(t.said.len());
        let before = at.checked_sub(1).and_then(|i| t.said.get(i));
        if before.is_some_and(|s| s.agent && s.text == text) {
            return;
        }
        let said = Said {
            agent: true,
            text,
            changed,
            at: now_ms(),
            ..Said::default()
        };
        t.said.insert(*at, said);
        *at += 1;
        // Whoever resolved it meanwhile is done with it all the same. What was said to others since
        // then is no business of the agent's.
        let last = t.said[*at..].iter().all(|s| !s.by.is_empty());
        if last && t.with.is_empty() && t.stands != Stands::Resolved {
            t.stands = Stands::Answered;
        }
    }

    /// The turn is over. What it left without a word is open again, or goes back to waiting if it
    /// went wrong.
    fn over(&mut self, wrong: bool, ended: bool) -> bool {
        let moved = self.follow();
        let came = std::mem::take(&mut self.came);
        for t in self.threads.iter().filter(|t| came.contains(&t.id)) {
            self.answered.insert(match t.root.as_str() {
                "" => self.root.display().to_string(),
                root => root.to_owned(),
            });
        }
        // The others are with chats of their own.
        let own = |t: &Thread| t.with.is_empty();
        let sent = |t: &Thread| own(t) && t.stands == Stands::Sent && came.contains(&t.id);
        let left: Vec<u64> = self
            .threads
            .iter()
            .filter(|t| sent(t))
            .map(|t| t.id)
            .collect();
        let last = std::mem::take(&mut self.last);
        if let [one] = left[..]
            && self.were.len() == 1
            && !last.trim().is_empty()
        {
            // The number is easily forgotten when there is only one.
            self.answer(one, last.trim().to_owned());
        }
        for t in { self.threads.iter_mut() }.filter(|t| own(t) && t.stands == Stands::Sent) {
            t.stands = match came.contains(&t.id) {
                true if !wrong => Stands::Open,
                // It is on its way, and the next turn has it.
                false if !ended => continue,
                _ => Stands::Unsent,
            };
        }
        // Some answer first and change the file then.
        let ids: Vec<u64> = self.were.keys().copied().collect();
        for id in ids {
            let changed = self.changed(id);
            let at = self.were.get(&id).map_or(0, |w| w.1);
            if let Ok(t) = self.find(id)
                && let Some(s) = at.checked_sub(1).and_then(|i| t.said.get_mut(i))
                && s.agent
            {
                s.changed = changed;
            }
        }
        let any = !came.is_empty();
        self.were.retain(|id, _| !came.contains(id) && !ended);
        moved || any
    }

    /// Where the file of a comment differs from what it was when it was sent, next to its line.
    fn changed(&self, id: u64) -> Option<Spot> {
        let t = self.threads.iter().find(|t| t.id == id)?;
        let ((was, _), now) = (self.were.get(&id)?, self.text_of(t)?);
        if *was == now {
            return None;
        }
        let file = t.at.file.as_str();
        let line = match t.at.side {
            Side::New => t.at.line as usize,
            // Where it was isn't known, so the first change is taken, if that can't be for another.
            Side::Old => {
                let same = |t: &&Thread| self.were.contains_key(&t.id) && t.at.file == file;
                if self.threads.iter().filter(same).count() > 1 {
                    return None;
                }
                0
            }
        };
        let line = change_near(was, &now, line)?;
        Some(Spot {
            file: t.at.file.clone(),
            side: Side::New,
            line: line as u32,
        })
    }
}

/// From where on the session's agent has answered nothing.
fn answered_to(t: &Thread) -> usize {
    let own = |s: &Said| s.agent && s.by.is_empty();
    t.said.iter().rposition(own).map_or(0, |i| i + 1)
}

/// What was said to the session's agent and not sent yet.
fn waiting(t: &Thread) -> impl Iterator<Item = &Said> {
    let any = t.waits || t.stands == Stands::Unsent && t.with.is_empty();
    let from = if any { answered_to(t) } else { t.said.len() };
    { t.said[from..].iter() }.filter(|s| !s.agent && s.by.is_empty())
}

/// Who the last thing in a comment was said to: a kind of chat, or the session's agent.
fn turn_to(t: &mut Thread, to: &str) {
    // A chat of another kind knows nothing of it.
    if !to.is_empty() && { t.said.iter() }.any(|s| !s.by.is_empty() && s.by != to) {
        t.chat.clear();
    }
    let waiting = t.stands == Stands::Unsent && t.said.len() > 1 && t.with.is_empty();
    t.waits = !to.is_empty() && (t.waits || waiting);
    to.clone_into(&mut t.with);
    if let Some(s) = t.said.last_mut() {
        to.clone_into(&mut s.by);
    }
}

/// After a chat has answered it, what was said to the session's agent before waits again.
fn back(t: &mut Thread) {
    if std::mem::take(&mut t.waits) {
        t.with.clear();
        t.stands = Stands::Unsent;
    }
}

/// Notes the lines around that of a comment, by which it is found again.
fn around(lines: &[&str], at: usize, t: &mut Thread) {
    let near = |i: Option<usize>| i.and_then(|i| lines.get(i)).map_or("", |l| *l);
    near(at.checked_sub(1)).clone_into(&mut t.before);
    near(Some(at + 1)).clone_into(&mut t.after);
}

/// The line of a comment in a file as it is now: the nearest that reads the same, those first that
/// have the same around them, or else the one between its neighbors.
fn place(lines: &[&str], t: &Thread) -> Option<usize> {
    let want = t.at.line.max(1) as usize - 1;
    let alike = |i: usize| {
        let near = |i: Option<usize>, s: &str| {
            !s.trim().is_empty() && i.and_then(|i| lines.get(i)).is_some_and(|l| *l == s)
        };
        (
            near(i.checked_sub(1), &t.before),
            near(Some(i + 1), &t.after),
        )
    };
    let score = |i: usize| {
        let (b, a) = alike(i);
        (usize::from(b) + usize::from(a), i)
    };
    let nearest = |all: &mut dyn Iterator<Item = usize>| {
        all.max_by_key(|i| (score(*i).0, std::cmp::Reverse(i.abs_diff(want))))
    };
    let blank = t.code.trim().is_empty();
    let same = |i: &usize| lines[*i] == t.code && (!blank || *i == want || score(*i).0 > 0);
    let found = nearest(&mut (0..lines.len()).filter(same));
    found.or_else(|| nearest(&mut (0..lines.len()).filter(|i| score(*i).0 > 0)))
}

impl Hub {
    /// The comments of a session, which are read when they are first wanted.
    pub(crate) fn notes_of(&mut self, session: &str) -> Result<&mut Notes, RpcError> {
        if !self.reviews.contains_key(session) {
            let cwd = match self.live.get(session) {
                Some(l) => PathBuf::from(&l.cwd),
                None => {
                    let known = load_session(&self.s.home, session);
                    known
                        .ok_or_else(|| RpcError::failed(format!("There is no session {session}.")))?
                        .cwd
                }
            };
            let root = Config::load(&self.env)
                .map_or_else(|_| cwd.clone(), |c| Place::find(&c, &cwd).root().to_owned());
            let n = Notes::load(&self.s.home, session, root);
            self.reviews.insert(session.to_owned(), n);
        }
        let n = self.reviews.get_mut(session);
        n.ok_or_else(|| RpcError::failed("The comments can't be read."))
    }

    pub(crate) fn save_notes(&mut self, session: &str) -> Result<(), RpcError> {
        let Some(n) = self.reviews.get(session) else {
            return Ok(());
        };
        let at = path(&self.s.home, session);
        let text = serde_json::to_vec(&n.threads).unwrap_or_default();
        if n.threads.is_empty() && !at.exists() {
            return Ok(());
        }
        // A new session has no folder before its first message.
        let made = at.parent().map_or(Ok(()), fs::create_dir_all);
        let new = at.with_extension("new");
        made.and_then(|()| fs::write(&new, text))
            .and_then(|()| fs::rename(&new, &at))
            .map_err(|e| RpcError::failed(format!("The comments can't be kept: {e}.")))
    }

    pub(crate) fn tell_notes(&mut self, session: &str) {
        if let Some(n) = self.reviews.get(session) {
            let threads = n.threads.clone();
            self.publish(session, &Event::Notes { threads }.into());
        }
        self.write_rb(session);
    }

    /// The checkouts in which the agent answered comments in the turn that is over.
    pub(crate) fn answered_in(&mut self, session: &str) -> Vec<String> {
        let n = self.reviews.get_mut(session);
        n.map_or_else(Vec::new, |n| n.answered.drain().collect())
    }

    /// Puts all comments that are known here where their lines are now: somebody is about to look at
    /// the files as they are.
    pub(crate) fn follow_notes(&mut self) {
        let mut moved = Vec::new();
        for (session, n) in &mut self.reviews {
            if n.follow() {
                moved.push(session.clone());
            }
        }
        for session in moved {
            // They are found again the same way if they can't be kept.
            let _ = self.save_notes(&session);
            self.tell_notes(&session);
        }
    }

    /// The comments for a client that opens a session, if there are any.
    pub(crate) fn notes_for(&mut self, session: &str) -> Option<Event> {
        let known = self.reviews.contains_key(session);
        if !known && !path(&self.s.home, session).exists() {
            return None;
        }
        let n = self.notes_of(session).ok()?;
        n.follow();
        let threads = n.threads.clone();
        (!threads.is_empty()).then_some(Event::Notes { threads })
    }

    /// What `notes.NAME` does. Each answers with all comments of the session.
    pub(crate) fn note(&mut self, peer: u64, name: &str, mut p: Value) -> Result<Value, RpcError> {
        let session = p["session"].as_str().unwrap_or_default().to_owned();
        if session.is_empty() {
            return Err(RpcError::bad("\"session\" is missing."));
        }
        match name {
            "list" => {
                self.notes_of(&session)?.follow();
            }
            "change" => {
                let c: NoteChange = serde_json::from_value(p["change"].take())
                    .map_err(|e| RpcError::bad(format!("notes.change: \"change\": {e}.")))?;
                let to = match &c {
                    NoteChange::Add { text, .. } | NoteChange::Reply { text, .. } => {
                        self.addressee(&session, text)?
                    }
                    _ => String::new(),
                };
                let n = self.notes_of(&session)?;
                let before = n.threads.clone();
                let said = n.change(c, &to)?;
                if let Err(e) = self.save_notes(&session) {
                    self.notes_of(&session)?.threads = before;
                    return Err(e);
                }
                if let Some(id) = said {
                    self.put_question(&session, id);
                }
                self.tell_notes(&session);
            }
            "send" if self.is_question(&session, p["only"].as_u64()) => {}
            "send" => {
                if !self.live.get(&session).is_some_and(Live::open) {
                    return Err(RpcError::failed(
                        "The session isn't open, so the comments weren't sent.",
                    ));
                }
                let only = p["only"].as_u64();
                self.hand_over(peer, &session, only.as_ref().map(std::slice::from_ref))?;
            }
            _ => {
                return Err(RpcError {
                    code: RpcError::NO_METHOD,
                    message: format!("There is no method notes.{name}."),
                });
            }
        }
        let threads = &self.notes_of(&session)?.threads;
        Ok(json!({"threads": threads}))
    }

    /// Gives the session's agent all comments that wait, or only these. Every comment comes to it
    /// by this way, wherever it was made. `peer` is the client that wants it, or 0.
    fn hand_over(
        &mut self,
        peer: u64,
        session: &str,
        only: Option<&[u64]>,
    ) -> Result<(), RpcError> {
        let (text, ids) = self.notes_of(session)?.send(only)?;
        self.give(peer, session, Command::Prompt { text, queue: false })?;
        if let Some(l) = self.live.get_mut(session) {
            l.told();
        }
        self.notes_of(session)?.sent(&ids);
        self.save_notes(session)?;
        self.tell_notes(session);
        let threads = &self.notes_of(session)?.threads;
        let about = threads.iter().filter(|t| ids.contains(&t.id));
        let roots: Vec<String> = about.map(|t| t.root.clone()).collect();
        self.told(session, &roots);
        Ok(())
    }

    /// The comments with these numbers, each with the text that its writer agreed to show.
    pub(crate) fn threads_for(
        &mut self,
        session: &str,
        want: Vec<PullNote>,
    ) -> Result<Vec<(Thread, String)>, RpcError> {
        let n = self.notes_of(session)?;
        n.follow();
        let all = want.into_iter().map(|w| {
            let t = n.find(w.id)?.clone();
            if t.gone {
                let at = format!("{}:{}", t.at.file, t.at.line);
                return Err(RpcError::failed(format!(
                    "The line that {at} was about is gone, so GitHub can't show it. Nothing was posted."
                )));
            }
            Ok((t, w.text))
        });
        all.collect()
    }

    /// These are on GitHub now, where what is said about them goes on.
    pub(crate) fn posted(&mut self, session: &str, ids: &[u64]) {
        if ids.is_empty() {
            return;
        }
        if let Ok(n) = self.notes_of(session) {
            for t in n.threads.iter_mut().filter(|t| ids.contains(&t.id)) {
                t.stands = Stands::Resolved;
            }
            let _ = self.save_notes(session);
            self.tell_notes(session);
        }
    }

    /// Keeps the comments in step with what the agent says and does.
    pub(crate) fn mind_notes(&mut self, session: &str, h: &Happened) {
        let wrong = self.live.get(session).is_some_and(|l| l.wrong);
        let Some(n) = self.reviews.get_mut(session) else {
            return;
        };
        if h.agent.is_some() || n.threads.is_empty() {
            return;
        }
        let differs = match &h.event {
            Event::Answer { text } if !n.were.is_empty() => n.heard(text),
            Event::User { text } => {
                let ids = read_notes(text).map(|(_, c)| note_ids(c));
                n.came.extend(ids.into_iter().flatten());
                false
            }
            Event::Idle { aborted } => n.over(wrong && !aborted, false),
            Event::Stopped => n.over(false, true),
            _ => false,
        };
        if differs {
            // They are still there while the server runs, and are written with the next change.
            let _ = self.save_notes(session);
            self.tell_notes(session);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_stays_with_its_line() {
        let was = ["a", "}", "b", "x = 1", "}", "c", "}"];
        let mut t = Thread {
            code: "}".into(),
            ..Thread::default()
        };
        t.at.line = 5;
        around(&was, 4, &mut t);
        let at = |now: &[&str]| place(now, &t);
        assert_eq!(at(&was), Some(4));
        // The others that read the same are nearer now.
        let now = ["a", "}", "b", "}", "b", "}", "x = 1", "}", "c"];
        assert_eq!(at(&now), Some(7));
        // It reads otherwise, but is where it was.
        assert_eq!(at(&["x = 1", "};", "c"]), Some(1));
        assert_eq!(at(&["else"]), None);
        assert_eq!(at(&[]), None);
    }
}
