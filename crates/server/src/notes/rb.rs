//! Comments on the changes that are in review-base: what the user says there goes to the session's
//! agent, and what is said here goes there, so that both have the whole thread. Its file says how
//! things are there. Whatever stands here and not there is written, and then the file is read again.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use cheaphand_core::{
    Env, RbBy, RbComment, RbFor, RbStands, ReviewBase, now_ms, rb_file, rb_stands, rb_user,
};
use cheaphand_protocol::{Event, RbThread, Said, Side, Spot, Stands, Thread, addressed};

use super::{Notes, around, place, turn_to, waiting};
use crate::hub::{Hub, Note};
use crate::live::Live;
use crate::tree;

/// How long the user must have written nothing before the agent gets their comments: they often
/// write several, or go on with a thought.
const PAUSE: Duration = Duration::from_secs(30);

/// When something that review-base didn't take is tried again.
const AGAIN: Duration = Duration::from_secs(60);

/// What is known of a session's reviews in review-base.
#[derive(Default)]
pub(crate) struct InRb {
    /// Their checkouts, with their numbers there.
    reviews: Vec<(String, u64)>,
    /// How its file was when it was read last.
    stamp: Option<(SystemTime, u64)>,
    /// It is being read or written to.
    busy: bool,
    /// When it didn't take something, until it is tried again; and whether the user knows.
    failed: Option<Instant>,
    told: bool,
}

/// How the comments of a review stand there.
pub(crate) struct There {
    root: String,
    number: u64,
    comments: Vec<RbComment>,
    /// When it was closed there.
    closed: Option<u64>,
    /// Who the user is there.
    user: String,
}

pub(crate) enum FromRb {
    Read {
        session: String,
        there: Option<Vec<There>>,
    },
    /// What it took, and why it didn't take the next one.
    Wrote {
        session: String,
        done: Vec<Write>,
        failed: Option<String>,
    },
}

/// Something to write there.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Write {
    /// The thread that it is about.
    thread: u64,
    root: String,
    number: u64,
    what: What,
}

#[derive(Debug, PartialEq, Eq)]
enum What {
    Comment {
        at: Spot,
        text: String,
    },
    /// `by` is the kind of chat that says it, if that isn't the session's own agent.
    Reply {
        id: u64,
        text: String,
        agent: bool,
        by: String,
    },
    Resolve {
        id: u64,
        on: bool,
    },
}

impl Write {
    fn run(&self, rb: &ReviewBase<'_>, session: &str) -> Result<(), String> {
        let root = Path::new(&self.root);
        match &self.what {
            What::Comment { at, text } => rb.comment(root, self.number, at, text),
            What::Reply {
                id,
                text,
                agent,
                by,
            } => {
                let by = if *agent {
                    RbFor::Agent(session, by)
                } else {
                    RbFor::User
                };
                rb.reply(root, self.number, *id, by, text)
            }
            What::Resolve { id, on } => rb.resolve(root, self.number, *id, *on),
        }
    }
}

impl Notes {
    /// Takes in how the comments of a review stand there. Whether something is different here now.
    fn take_in(&mut self, there: &There, session: &str) -> bool {
        let before = self.threads.clone();
        for c in &there.comments {
            self.take_comment(c, there, session);
        }
        // One that was deleted there is over here as well.
        let is_there = |r: &RbThread| {
            let same = |c: &&RbComment| (c.id, c.at) == (r.id, r.at);
            r.review != there.number || there.comments.iter().any(|c| same(&c))
        };
        self.threads.retain(|t| {
            t.rb.as_ref().is_none_or(is_there) || t.said.iter().any(|s| s.agent || !s.rb)
        });
        for t in &mut self.threads {
            if t.rb.as_ref().is_some_and(|r| !is_there(r)) {
                t.rb = None;
                t.stands = Stands::Resolved;
            }
        }
        before != self.threads
    }

    fn take_comment(&mut self, c: &RbComment, there: &There, session: &str) {
        let all = c.said(&there.user, session);
        let same = |r: &RbThread| (r.review, r.id, r.at) == (there.number, c.id, c.at);
        let at = { self.threads.iter() }.position(|t| t.rb.as_ref().is_some_and(same));
        let link = |seen| RbThread {
            review: there.number,
            id: c.id,
            at: c.at,
            seen,
            resolved: false,
        };
        let at = match at {
            Some(at) => at,
            // It was written there from here.
            None if all[0].by == RbBy::Here => {
                let spot = c.spot();
                let is = |t: &Thread| {
                    t.rb.is_none()
                        && (&t.at.file, t.at.side) == (&spot.file, spot.side)
                        && t.said.first().is_some_and(|s| s.text.trim() == all[0].text)
                };
                let Some(at) = self.threads.iter().position(is) else {
                    return;
                };
                self.threads[at].rb = Some(link(0));
                at
            }
            None => {
                // It is the agent's turn if the user had the last word, or agreed with a finding.
                let last = all.last().map(|s| &s.by);
                if c.resolved || last != Some(&RbBy::User) && !(c.accepted() && all.len() == 1) {
                    return;
                }
                let t = Thread {
                    id: self.threads.iter().map(|t| t.id).max().unwrap_or(0) + 1,
                    root: there.root.clone(),
                    at: c.spot(),
                    code: c.text.clone().unwrap_or_default(),
                    rb: Some(link(0)),
                    ..Thread::default()
                };
                self.threads.push(self.at_its_line(t));
                self.threads.len() - 1
            }
        };
        let t = &mut self.threads[at];
        let Some(rb) = &mut t.rb else { return };
        let (new, was) = (all.len() > rb.seen, rb.resolved);
        let from = std::mem::replace(&mut rb.seen, all.len());
        rb.resolved = c.resolved;
        for (i, s) in all.into_iter().enumerate().skip(from) {
            let agent = s.by == RbBy::Agent;
            if agent || s.by == RbBy::Here {
                let is = |o: &Said| o.agent == agent && o.text.trim() == s.text;
                let known = t.said.iter().any(is);
                if let Some(own) = t.said.iter_mut().find(|o| !o.rb && is(o)) {
                    own.rb = true;
                }
                if known || !agent {
                    continue;
                }
            }
            let lines = match c.from {
                Some(from) if i == 0 && from < c.line => format!("Lines {from} to {}: ", c.line),
                _ => String::new(),
            };
            let text = match &s.by {
                RbBy::Other(who) => format!("{who}: {lines}{}", s.text),
                RbBy::User if !lines.is_empty() && addressed(&s.text).is_some_and(|a| !a.sure) => {
                    let (who, rest) = s
                        .text
                        .split_once(char::is_whitespace)
                        .unwrap_or((&s.text, ""));
                    format!("{who} {lines}{rest}")
                }
                _ => format!("{lines}{}", s.text),
            };
            t.said.push(Said {
                agent,
                text,
                at: s.at * 1000,
                rb: true,
                ..Said::default()
            });
            match s.by {
                RbBy::User => {
                    turn_to(t, "");
                    t.stands = Stands::Unsent;
                }
                RbBy::Agent if t.stands != Stands::Unsent => t.stands = Stands::Answered,
                _ => {}
            }
        }
        if new && from == 0 && c.accepted() && t.stands == Stands::Unsent {
            t.said.push(Said {
                text: "Accepted: do that.".to_owned(),
                at: c.at * 1000,
                rb: true,
                ..Said::default()
            });
        }
        if c.resolved && !was {
            t.stands = Stands::Resolved;
        } else if was && !c.resolved && t.stands == Stands::Resolved {
            t.stands = match t.said.last().is_some_and(|s| s.agent) {
                true => Stands::Answered,
                false => Stands::Open,
            };
        }
    }

    fn at_its_line(&self, mut t: Thread) -> Thread {
        if t.at.side == Side::New
            && let Some(text) = self.text_of(&t)
        {
            let lines: Vec<&str> = text.lines().collect();
            if t.code.is_empty() {
                let i = (t.at.line as usize).saturating_sub(1);
                lines.get(i).map_or("", |l| *l).clone_into(&mut t.code);
            }
            if let Some(at) = place(&lines, &t) {
                t.at.line = at as u32 + 1;
                around(&lines, at, &mut t);
            }
        }
        t
    }

    /// review-base took these. That is noted at once: if its file showed them otherwise, they would
    /// be written again and again.
    fn wrote(&mut self, done: &[Write]) {
        for w in done {
            let Some(t) = self.threads.iter_mut().find(|t| t.id == w.thread) else {
                continue;
            };
            let (text, agent) = match &w.what {
                What::Comment { text, .. } => (text, false),
                What::Reply { text, agent, .. } => (text, *agent),
                What::Resolve { on, .. } => {
                    if let Some(r) = &mut t.rb {
                        r.resolved = *on;
                    }
                    continue;
                }
            };
            let mut own = t.said.iter_mut();
            if let Some(s) = own.find(|s| !s.rb && s.agent == agent && s.text == *text) {
                s.rb = true;
            }
        }
    }

    /// What stands here and not there.
    fn to_write(&self, reviews: &[(String, u64)]) -> Vec<Write> {
        let mut out = Vec::new();
        for t in &self.threads {
            let is = |root: &str| match t.root.as_str() {
                "" => Path::new(root) == self.root,
                r => r == root,
            };
            let Some((root, number)) = reviews.iter().find(|(root, _)| is(root)) else {
                continue;
            };
            let mut write = |what| {
                out.push(Write {
                    thread: t.id,
                    root: root.clone(),
                    number: *number,
                    what,
                });
            };
            let resolved = t.stands == Stands::Resolved;
            let sent = |s: &&Said| !waiting(t).any(|w| std::ptr::eq(w, *s));
            let Some(rb) = &t.rb else {
                // It has no place there without a line. What follows comes once it is there.
                if let Some(first) = { t.said.first() }.filter(|s| !s.agent && !s.rb && sent(s))
                    && !(resolved || t.gone || t.at.file.is_empty())
                {
                    write(What::Comment {
                        at: t.at.clone(),
                        text: first.text.clone(),
                    });
                }
                continue;
            };
            if rb.review != *number {
                continue;
            }
            if resolved != rb.resolved {
                write(What::Resolve {
                    id: rb.id,
                    on: resolved,
                });
            }
            // A word more would open it again.
            for s in { t.said.iter() }.filter(|s| !s.rb && !resolved && sent(s)) {
                write(What::Reply {
                    id: rb.id,
                    text: s.text.clone(),
                    agent: s.agent,
                    by: s.by.clone(),
                });
            }
        }
        out
    }

    /// What the user said there since the agent's last answer that may name who it is for: each with
    /// its comment and its place in that.
    fn named(&self) -> Vec<(u64, usize, String)> {
        let mut out = Vec::new();
        for t in &self.threads {
            for s in waiting(t).filter(|s| s.rb && s.text.starts_with('@')) {
                let i = t.said.iter().position(|o| std::ptr::eq(o, s));
                out.push((t.id, i.unwrap_or_default(), s.text.clone()));
            }
        }
        out
    }

    /// Notes that this was said to another kind of chat.
    fn address(&mut self, id: u64, i: usize, to: &str) {
        let Ok(t) = self.find(id) else { return };
        if let Some(s) = t.said.get_mut(i) {
            to.clone_into(&mut s.by);
        }
        to.clone_into(&mut t.with);
        t.stands = Stands::Unsent;
        t.waits = true;
        let waits = waiting(t).next().is_some();
        t.waits = waits;
    }

    /// The comments that the user made there and that the agent is to get by now: each once, and
    /// again only after the user says more. With each, how much was said.
    fn ripe(&self, now: u64) -> Vec<(u64, usize)> {
        let mut out = Vec::new();
        for t in self.threads.iter().filter(|t| t.with.is_empty()) {
            let at = waiting(t).filter(|s| s.rb).map(|s| s.at).max();
            if at.is_none() || self.handed.get(&t.id) == Some(&t.said.len()) {
                continue;
            }
            if at.is_some_and(|at| now.saturating_sub(at) < PAUSE.as_millis() as u64) {
                // They are still at it.
                return Vec::new();
            }
            out.push((t.id, t.said.len()));
        }
        out
    }

    /// The agent gets these now.
    fn give(&mut self, ripe: Vec<(u64, usize)>) -> Vec<u64> {
        self.handed.extend(ripe.iter().copied());
        ripe.into_iter().map(|(id, _)| id).collect()
    }
}

/// Reads how the reviews stand, unless comments to them go to another session now.
fn read(home: &Path, env: &Env, session: &str, reviews: &[(String, u64)]) -> Option<Vec<There>> {
    let numbers: Vec<u64> = reviews.iter().map(|r| r.1).collect();
    let all = rb_stands(env, &numbers)?.into_iter();
    let mut all: HashMap<u64, RbStands> = all.map(|r| (r.number, r)).collect();
    let there = reviews.iter().filter_map(|(root, number)| {
        let r = all.remove(number)?;
        tree::sent_last(home, session, *number).then(|| There {
            root: root.clone(),
            number: *number,
            comments: r.comments,
            closed: r.closed,
            user: rb_user(env, Path::new(root)),
        })
    });
    Some(there.collect())
}

impl Hub {
    /// Looks up which reviews of an open session are in review-base.
    pub(crate) fn know_reviews(&mut self, session: &str) {
        let reviews = tree::in_review_base(&self.s.home, session);
        if reviews.is_empty() {
            self.in_rb.remove(session);
            return;
        }
        let r = self.in_rb.entry(session.to_owned()).or_default();
        r.reviews = reviews;
        r.stamp = None;
    }

    /// Reads review-base's file where it is another one than before, and passes on what is due.
    pub(crate) fn look_at_rb(&mut self) {
        let all: Vec<String> = self.in_rb.keys().cloned().collect();
        for session in all {
            let Some(l) = self.live.get(&session).filter(|l| l.open()) else {
                continue;
            };
            let env = l.env.clone();
            let stamp = rb_file(&env).and_then(|f| {
                let m = std::fs::metadata(f).ok()?;
                Some((m.modified().ok()?, m.len()))
            });
            let Some(r) = self.in_rb.get_mut(&session) else {
                continue;
            };
            let due = r.failed.is_some_and(|f| f.elapsed() > AGAIN);
            if !r.busy && stamp.is_some() && (r.stamp != stamp || due) {
                (r.busy, r.stamp) = (true, stamp);
                let (home, reviews) = (self.s.home.clone(), r.reviews.clone());
                let (notes, session) = (self.notes.clone(), session.clone());
                tokio::task::spawn_blocking(move || {
                    let there = read(&home, &env, &session, &reviews);
                    let _ = notes.send(Note::Rb(FromRb::Read { session, there }));
                });
            }
            self.hand_over_ripe(&session);
        }
    }

    pub(crate) fn heard_rb(&mut self, f: FromRb) {
        match f {
            FromRb::Read { session, there } => {
                let Some(r) = self.in_rb.get_mut(&session) else {
                    return;
                };
                r.busy = false;
                let Some(there) = there else { return };
                // Those of which another session is told are none of this one's business.
                r.reviews = there.iter().map(|t| (t.root.clone(), t.number)).collect();
                let closed = there.iter().filter_map(|t| Some((t.number, t.closed?)));
                if tree::closed(&self.s.home, &session, closed) {
                    self.intents.news = true;
                    self.announce();
                }
                let Ok(n) = self.notes_of(&session) else {
                    return;
                };
                let differs = there.iter().filter(|t| n.take_in(t, &session)).count();
                let named = n.named();
                for (id, i, text) in named {
                    self.ask_or_leave(&session, id, i, &text);
                }
                if differs > 0 {
                    // Without a place to keep them they are read again next time.
                    let _ = self.save_notes(&session);
                    self.tell_notes(&session);
                }
                if let Some(r) = self.in_rb.get_mut(&session) {
                    r.failed = r.failed.filter(|f| f.elapsed() <= AGAIN);
                }
                self.write_rb(&session);
            }
            FromRb::Wrote {
                session,
                done,
                failed,
            } => {
                if let Some(n) = self.reviews.get_mut(&session) {
                    n.wrote(&done);
                    let _ = self.save_notes(&session);
                }
                let Some(r) = self.in_rb.get_mut(&session) else {
                    return;
                };
                r.busy = false;
                r.stamp = None;
                r.failed = failed.as_ref().map(|_| Instant::now());
                let told = std::mem::replace(&mut r.told, failed.is_some());
                if let Some(why) = failed.filter(|_| !told) {
                    let why = why.trim_end_matches('.');
                    let text = format!(
                        "review-base didn't take what was said to a comment: {why}. It stands here, and is tried again."
                    );
                    self.say(&session, Event::Note { text });
                }
                self.look_at_rb();
            }
        }
    }

    /// Hands what the user said there to the chat that they name, if they do.
    fn ask_or_leave(&mut self, session: &str, id: u64, i: usize, text: &str) {
        let to = self.addressee(session, text);
        let Ok(n) = self.notes_of(session) else {
            return;
        };
        match to {
            Ok(to) if to.is_empty() => {}
            Ok(to) => {
                n.address(id, i, &to);
                self.put_question(session, id);
            }
            // Its writer is told there, and the agent can't take it for something to do.
            Err(e) => {
                let to = addressed(text).map(|a| a.to).unwrap_or_default();
                n.address(id, i, &to);
                n.told(id, &to, format!("_{}_", e.message));
            }
        }
    }

    /// Writes there what only stands here.
    pub(super) fn write_rb(&mut self, session: &str) {
        let Some(r) = self.in_rb.get(session) else {
            return;
        };
        if r.failed.is_some() {
            return;
        }
        // Until it was read, nobody knows what is there.
        if r.busy || r.stamp.is_none() {
            return;
        }
        let (Some(l), Some(n)) = (self.live.get(session), self.reviews.get(session)) else {
            return;
        };
        let all = n.to_write(&r.reviews);
        if all.is_empty() {
            return;
        }
        let env = l.env.clone();
        if let Some(r) = self.in_rb.get_mut(session) {
            r.busy = true;
        }
        let (notes, session) = (self.notes.clone(), session.to_owned());
        tokio::task::spawn_blocking(move || {
            let (mut done, mut failed) = (Vec::new(), None);
            match ReviewBase::find(&env) {
                Some(rb) => {
                    for w in all {
                        match w.run(&rb, &session) {
                            Ok(()) => done.push(w),
                            Err(why) => {
                                failed = Some(why);
                                break;
                            }
                        }
                    }
                }
                None => failed = Some("rb isn't installed any more".to_owned()),
            }
            let _ = notes.send(Note::Rb(FromRb::Wrote {
                session,
                done,
                failed,
            }));
        });
    }

    /// Gives the agent the comments that wait for it.
    fn hand_over_ripe(&mut self, session: &str) {
        if !self.live.get(session).is_some_and(Live::open) {
            return;
        }
        let Some(n) = self.reviews.get_mut(session) else {
            return;
        };
        let ripe = n.ripe(now_ms());
        // Since a rewind they wait in the one that goes on, too, and only its agent gets them.
        if ripe.is_empty() || tree::is_left(&self.s.home, session) {
            return;
        }
        let ids = n.give(ripe);
        // Without a place to keep that they were sent, they were sent all the same.
        let _ = self.hand_over(0, session, Some(&ids));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const AT: u64 = 1_000;

    fn there(comments: Value) -> There {
        There {
            root: "/w".into(),
            closed: None,
            number: 7,
            comments: serde_json::from_value(comments).unwrap(),
            user: "Jeff".into(),
        }
    }

    fn by(author: &str, body: &str, session: Option<&str>) -> Value {
        let meta = session.map(|s| json!({"session": s}));
        json!({"author": author, "body": body, "at": AT, "meta": meta})
    }

    fn comment(id: u64, all: &[Value], more: &Value) -> Value {
        let mut c = all[0].clone();
        let own = json!({"id": id, "path": "a.rs", "line": 3, "text": "x", "replies": &all[1..]});
        for v in [&own, more] {
            let v = v.as_object().unwrap().clone();
            c.as_object_mut().unwrap().extend(v);
        }
        c
    }

    fn texts(n: &Notes) -> Vec<Vec<&str>> {
        let all = n.threads.iter();
        all.map(|t| t.said.iter().map(|s| &*s.text).collect())
            .collect()
    }

    fn given(n: &mut Notes, now: u64) -> Vec<u64> {
        let ripe = n.ripe(now);
        n.give(ripe)
    }

    #[test]
    fn what_the_user_says_there_comes_once_and_waits_for_a_pause() {
        let mut n = Notes::default();
        let jeff = |t: &str| by("Jeff", t, None);
        let none = json!({});
        let first = there(json!([
            comment(1, &[jeff("why?")], &none),
            comment(2, &[jeff("done with")], &json!({"resolved": true})),
            comment(3, &[by("Claude Code", "a bug", None)], &none),
            comment(4, &[by("Jeff", "an agent", Some("t"))], &none),
            comment(
                5,
                &[by("Claude Code", "leaks", None)],
                &json!({"suggested": true, "verdict": "accepted"})
            ),
            comment(6, &[jeff("both")], &json!({"from": 1, "side": "base"})),
        ]));
        assert!(n.take_in(&first, "s"));
        assert!(!n.take_in(&first, "s"), "nothing is new the second time");
        let want: [&[&str]; 3] = [
            &["why?"],
            &["Claude Code: leaks", "Accepted: do that."],
            &["Lines 1 to 3: both"],
        ];
        assert_eq!(texts(&n), want);
        assert_eq!(n.threads[2].at.side, Side::Old);

        let ms = AT * 1000;
        assert!(given(&mut n, ms + 29_000).is_empty());
        assert_eq!(given(&mut n, ms + 30_000), [1, 2, 3]);
        assert!(
            given(&mut n, ms + 99_000).is_empty(),
            "a turn that fails isn't tried forever"
        );

        // It says more, and has it resolved.
        n.threads[0].stands = Stands::Answered;
        let more = there(json!([
            comment(
                1,
                &[jeff("why?"), by("CheapHand", "so", Some("s")), jeff("and?")],
                &none
            ),
            comment(
                6,
                &[jeff("both")],
                &json!({"from": 1, "side": "base", "resolved": true})
            ),
        ]));
        assert!(n.take_in(&more, "s"));
        assert_eq!(
            texts(&n),
            [vec!["why?", "so", "and?"], vec!["Lines 1 to 3: both"]]
        );
        assert_eq!(n.threads[1].stands, Stands::Resolved);
        assert_eq!(given(&mut n, ms + 99_000), [1]);
    }

    #[test]
    fn a_question_there_never_comes_to_the_agent() {
        let mut n = Notes::default();
        let jeff = |t: &str| by("Jeff", t, None);
        let lines = json!({"from": 1});
        let mut all = vec![
            comment(1, &[jeff("fix it"), jeff("@ask why?")], &json!({})),
            comment(2, &[jeff("@ask is it?")], &lines),
        ];
        n.take_in(&there(json!(all)), "s");
        let named = n.named();
        let want = [(1, 1, "@ask why?"), (2, 0, "@ask Lines 1 to 3: is it?")];
        assert_eq!(named, want.map(|w| (w.0, w.1, w.2.to_owned())));
        for (id, i, _) in named {
            n.address(id, i, "ask");
            n.asked(id, "chat");
        }
        let late = AT * 1000 + 99_000;
        assert!(n.named().is_empty() && given(&mut n, late).is_empty());
        for id in [1, 2] {
            n.told(id, "ask", "So.".into());
        }
        // What was meant for the agent still goes to it, and says what was asked.
        assert_eq!(given(&mut n, late), [1]);
        assert_eq!(n.threads[1].stands, Stands::Answered);

        // One without the name is for the agent, also after an answer.
        let answer = by("CheapHand @ask", "So.", Some("s"));
        all[1] = comment(
            2,
            &[jeff("@ask is it?"), answer, jeff("then don't")],
            &lines,
        );
        n.take_in(&there(json!(all)), "s");
        assert!(n.named().is_empty());
        assert_eq!(n.threads[1].with, "");
        assert_eq!(given(&mut n, late), [2]);
        let (text, _) = n.send(Some(&[2])).unwrap();
        assert!(text.contains("(@ask answered: So.)\nthen don't"), "{text}");
    }

    #[test]
    fn what_stands_here_is_written_there_once() {
        let mut n = Notes {
            root: "/w".into(),
            ..Notes::default()
        };
        let said = |agent, text: &str| Said {
            agent,
            text: text.into(),
            ..Said::default()
        };
        let at = |file: &str| Spot {
            file: file.into(),
            line: 3,
            ..Spot::default()
        };
        let thread = |id, file: &str, all: Vec<Said>, stands| Thread {
            id,
            at: at(file),
            said: all,
            stands,
            ..Thread::default()
        };
        n.threads = vec![
            thread(
                1,
                "a.rs",
                vec![said(false, "why?"), said(true, "so")],
                Stands::Answered,
            ),
            thread(2, "a.rs", vec![said(false, "not sent")], Stands::Unsent),
            thread(3, "", vec![said(false, "split it")], Stands::Sent),
        ];
        let reviews = [("/w".to_owned(), 7)];
        let what =
            |n: &Notes| -> Vec<What> { n.to_write(&reviews).into_iter().map(|w| w.what).collect() };
        let text = "why?".to_owned();
        assert_eq!(
            what(&n),
            [What::Comment {
                at: at("a.rs"),
                text
            }]
        );
        n.wrote(&n.to_write(&reviews));
        assert_eq!(what(&n), [], "though it can't be found there yet");

        let mut mine = by("Jeff", "why?", None);
        mine["meta"] = json!({"extra": {"via": "cheaphand"}});
        n.take_in(
            &there(json!([comment(4, &[mine.clone()], &json!({}))])),
            "s",
        );
        assert_eq!(n.threads[0].rb.as_ref().unwrap().id, 4);
        let reply = What::Reply {
            id: 4,
            text: "so".into(),
            agent: true,
            by: String::new(),
        };
        assert_eq!(what(&n), [reply]);
        n.wrote(&n.to_write(&reviews));
        let all = [mine, by("CheapHand", "so", Some("s"))];
        n.take_in(&there(json!([comment(4, &all, &json!({}))])), "s");
        assert_eq!((what(&n).len(), n.threads[0].said.len()), (0, 2));

        n.threads[0].stands = Stands::Resolved;
        assert_eq!(what(&n), [What::Resolve { id: 4, on: true }]);
        // Deleted there, it is over here.
        n.take_in(&there(json!([])), "s");
        assert!(n.threads[0].rb.is_none() && what(&n).is_empty());
    }
}
