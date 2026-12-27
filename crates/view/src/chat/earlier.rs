//! What was said before the part of a session that is here. It comes page by page as the user scrolls
//! up, and all of it for what has to look at everything.

use std::sync::Arc;

use cheaphand_protocol::{Earlier, Event, Happened, Opened};
use serde_json::Value;

use super::{Ask, Chat};
use crate::entry::Body;

/// How many keys are left out before those of the entries here, for all that comes before them.
const ROOM: u64 = 1 << 40;
/// How much one request asks for, when all of it is to come.
const MUCH: usize = 1 << 20;

/// What the user wants that everything has to be here for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Whole {
    /// The begin of it.
    Begin,
    Find(String),
    Copy(String),
    /// What was put aside when this was the last key.
    Aside(Box<Event>, u64),
}

#[derive(Debug, Clone, Default)]
pub(super) struct Older {
    /// How many things there are before what is here.
    before: u64,
    /// That isn't known yet, since nothing could be read from the session's file.
    unknown: bool,
    /// The key of the last entry that was read from it. It may turn out that something else was said.
    glance: u64,
    /// More is wanted than there was when it wasn't known.
    wanted: bool,
    /// A page is on its way.
    asked: bool,
    /// It can't be had, so what is here is all there is until the session is opened again.
    away: bool,
    /// What stands for all of it by now.
    aside: Option<Arc<str>>,
    /// What stood for a part of it, and doesn't any more.
    back: Vec<Arc<str>>,
    /// What waits for all of it.
    waits: Vec<Whole>,
    /// The key that the first entry here has.
    first: u64,
}

impl Chat {
    /// Whether not all of the session is here yet, and the rest can still come.
    pub const fn is_part(&self) -> bool {
        (self.older.before > 0 || self.older.unknown) && !self.older.away
    }

    /// Whether more of it can be asked for now.
    pub const fn lacks_earlier(&self) -> bool {
        let o = &self.older;
        !o.away && (o.before > 0 && !o.asked || o.unknown && !o.wanted)
    }

    /// The session is open, and only the end of it follows.
    pub(super) fn part_opened(&mut self, o: &Opened) {
        self.keys += ROOM;
        self.older = Older {
            before: o.before,
            unknown: o.glance && o.before == 0,
            first: self.keys + 1,
            ..Older::default()
        };
    }

    /// The last of what the session's file told is here.
    pub(super) fn glance_is_here(&mut self) {
        self.older.glance = self.keys;
    }

    /// What was read from the session's file isn't what was said, if there was something. That comes
    /// now, with so much before it.
    pub(super) fn earlier_is(&mut self, before: u64) {
        // What came since the session was opened keeps its keys, and there is room again after them.
        self.keys += ROOM;
        let o = &mut self.older;
        (o.before, o.unknown, o.asked) = (before, false, false);
        let gone = o.first..=o.glance;
        o.first = self.keys + 1;
        if !gone.is_empty() {
            self.entries.retain(|e| !gone.contains(&e.key));
            self.unread_anew();
        }
        if std::mem::take(&mut self.older.wanted) {
            self.nears_begin();
        }
        self.read_whole();
    }

    /// All that was said before what is here was put aside, too.
    pub(super) fn earlier_goes(&mut self, id: Arc<str>) {
        if self.older.before > 0 || self.older.unknown {
            self.older.aside.get_or_insert(id);
        }
    }

    /// What was put aside there is the conversation again.
    pub(super) fn earlier_is_back(&mut self, id: &str) {
        self.older.aside.take_if(|a| **a == *id);
        if self.is_part() {
            self.older.back.push(id.into());
        }
    }

    /// The user is about to see the begin of what is here.
    pub fn nears_begin(&mut self) {
        if self.older.unknown {
            self.older.wanted = true;
        } else {
            self.ask_earlier(0);
        }
    }

    fn ask_earlier(&mut self, size: usize) {
        if !self.is_part() || self.older.asked || self.session.is_empty() {
            return;
        }
        self.older.asked = true;
        self.ask(Ask::Earlier {
            session: self.session.clone(),
            before: self.older.before,
            size,
        });
    }

    /// Has everything come, and then does this.
    pub(crate) fn once_whole(&mut self, what: Whole) {
        self.older.waits.retain(|w| *w != what);
        self.older.waits.push(what);
        self.read_whole();
    }

    /// Goes to the begin of the session. The front end stays at the begin of what is here meanwhile.
    pub fn go_to_begin(&mut self) {
        if self.is_part() {
            self.once_whole(Whole::Begin);
        }
    }

    fn read_whole(&mut self) {
        if self.older.waits.is_empty() || self.older.unknown && self.is_part() {
            return;
        }
        if self.is_part() {
            return self.ask_earlier(MUCH);
        }
        for w in std::mem::take(&mut self.older.waits) {
            match w {
                Whole::Begin => {}
                Whole::Find(what) => self.find(&what),
                Whole::Copy(what) => self.copy_named(&what),
                Whole::Aside(e, key) => self.put_aside_then(*e, key),
            }
        }
    }

    /// A page is here, or not, if it can't be read.
    pub(super) fn earlier_came(&mut self, session: &str, before: u64, v: Value) {
        if session != self.session || before != self.older.before || !self.older.asked {
            return;
        }
        self.older.asked = false;
        let page = Earlier::read(v);
        self.put_before(page.events, page.before.min(before - 1));
        self.read_whole();
    }

    pub(super) fn earlier_failed(&mut self) {
        // One that was asked for before the session was opened again says nothing of it.
        if self.older.asked {
            self.earlier_stays_away();
        }
    }

    /// No more of it comes. What waits for all of it makes do with what is here.
    pub(super) fn earlier_stays_away(&mut self) {
        self.older.away = true;
        self.older.asked = false;
        self.read_whole();
    }

    /// Whether something is to be put aside once all is here.
    pub(super) fn pill_waits(&self) -> bool {
        let is = |w: &Whole| matches!(w, Whole::Aside(..));
        self.older.waits.iter().any(is)
    }

    /// Nothing is to be put aside with this one any more. Answers with whether something was.
    pub(super) fn waits_no_more(&mut self, id: &str) -> bool {
        let is = |w: &Whole| match w {
            Whole::Aside(e, _) => matches!(&**e, Event::Pill { id: i, .. } if i == id),
            _ => false,
        };
        let had = self.older.waits.len();
        self.older.waits.retain(|w| !is(w));
        self.older.waits.len() < had
    }

    fn put_before(&mut self, events: Vec<Happened>, before: u64) {
        let mut then = Self::new(&self.cwd, &self.home, self.opening.clone());
        then.clock = self.clock;
        (then.drafts_apart, then.in_tree) = (self.drafts_apart, self.in_tree);
        (then.now, then.came) = (self.now, self.now.max(1));
        then.older.before = before;
        for h in events {
            match h.agent {
                Some(call) => then.agent_did(&call, h.event),
                None => then.did(h.event),
            }
        }
        // Nothing of it goes on, or it would have been here, and it has all that it is to have.
        then.cut_calls(|_| true);
        then.earlier_stays_away();
        for id in &self.older.back {
            then.pill_gone(id);
        }
        let mut all = then.entries;
        all.retain(|e| !matches!(e.body, Body::Hello));
        let n = all.len();
        let was = self.older.first;
        let first = was.saturating_sub(n as u64);
        self.older.first = first;
        for (e, key) in all.iter_mut().zip(first..) {
            e.key = key;
            e.live = false;
            if e.aside.is_none() {
                e.aside.clone_from(&self.older.aside);
            }
        }
        self.older.before = before;
        if let Some(id) = then.older.aside {
            self.older.aside = Some(id);
        }
        // What came while the session was being opened may stand above.
        let at = self.entries.iter().position(|e| e.key >= was);
        let at = at.unwrap_or(self.entries.len());
        self.entries.splice(at..at, all);
        let shift = |i: &mut usize| *i += if *i >= at { n } else { 0 };
        self.reveal.iter_mut().for_each(shift);
        self.found.iter_mut().for_each(|f| shift(&mut f.entry));
    }
}
