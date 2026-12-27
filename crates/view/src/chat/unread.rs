//! What of a session its user hasn't seen: where that begins, until it was looked at.

use cheaphand_protocol::Opened;

use super::{Ask, Chat};
use crate::entry::Body;
use crate::menu::Menu;

#[derive(Debug, Clone, Default)]
pub(super) struct Unread {
    /// The user looks elsewhere, and this is the last entry that they saw.
    left: Option<Option<u64>>,
    /// A turn was over since.
    over: bool,
    /// How many turns before the end the new part of a session begins that was just opened.
    turns: u64,
    /// What is still to come of the past.
    past: u64,
    /// How long the turn had gone on that ran there when it was opened.
    works: u64,
    /// The turns that are new, and how long the last one goes on, for when the past comes again.
    again: (u64, u64),
    /// The first entry that is new, by its key.
    new: Option<u64>,
    /// The server knows that the user has the end before their eyes.
    told: bool,
    /// They marked it themselves, which holds until they were elsewhere.
    held: bool,
}

impl Chat {
    /// The first entry that is new to the user, by its key: a line stands over it.
    pub fn news(&self) -> Option<u64> {
        self.unread.new
    }

    /// The user looks here now, or no more.
    pub fn look(&mut self, on: bool) {
        self.focused = Some(on);
        if !on {
            self.unread.held = false;
            if self.unread.left.is_none() {
                // What is still being written is seen once it is whole.
                let seen = self.entries.iter().rev().find(|e| !e.live);
                self.unread.left = Some(seen.map(|e| e.key));
                self.unread.over = false;
                self.unread.new = None;
            }
        } else if let Some(left) = self.unread.left.take()
            && std::mem::take(&mut self.unread.over)
        {
            let from = left.and_then(|k| self.entries.iter().position(|e| e.key == k));
            self.news_from(from.map_or(0, |i| i + 1));
        }
    }

    fn news_from(&mut self, at: usize) {
        let mut rest = self.entries.iter().enumerate().skip(at);
        // What they said themselves elsewhere is none, and a new session begins with a greeting.
        let new = rest.find(|(_, e)| !matches!(e.body, Body::Hello | Body::User(_)));
        if let Some((i, key)) = new.map(|(i, e)| (i, e.key)) {
            let seen = |b: &Body| !matches!(b, Body::Hello);
            self.unread.new = self.entries[..i]
                .iter()
                .any(|e| seen(&e.body))
                .then_some(key);
            self.reveal = Some(i);
        }
    }

    /// What comes now is of the past.
    pub(super) fn is_past(&self) -> bool {
        self.unread.past > 0
    }

    /// The session was opened: `past` events follow of what was, and of that so many turns are
    /// new.
    pub(super) fn opened_with(&mut self, o: &Opened) {
        // Nobody is told of what is new in a chat beside a session.
        let turns = if self.is_beside() { 0 } else { o.turns };
        let u = &mut self.unread;
        (u.past, u.works, u.turns, u.told) = (o.past, o.works, turns, false);
        if o.before > 0 || o.glance {
            self.part_opened(o);
            self.unread.again = (turns, o.works);
        }
    }

    /// What was here of the past goes, and comes again.
    pub(super) fn unread_anew(&mut self) {
        let u = &mut self.unread;
        (u.new, (u.turns, u.works)) = (None, u.again);
    }

    /// Whether what was said last answers comments on the changes, so that it shows among those.
    pub fn answers_comments(&self) -> bool {
        let mut back = self.entries.iter().rev();
        let last = back.find(|e| e.key == self.noted_in || matches!(e.body, Body::User(_)));
        last.is_some_and(|e| matches!(e.body, Body::Summary { .. }))
    }

    /// Tells the server whether the user has the end of the conversation before their eyes, which
    /// makes the session a read one. `end` says whether that shows at all.
    pub fn sees(&mut self, end: bool) {
        if self.reveal.is_some() || self.unread.past > 0 {
            // What is new comes into view only now.
            return;
        }
        let here = self.ready && !self.session.is_empty() && !self.gone && !self.ended;
        let on = end && here && self.focused != Some(false);
        if on != self.unread.told && !self.unread.held {
            self.unread.told = on;
            let session = self.session.clone();
            self.ask(Ask::Look { session, on });
        }
    }

    /// Another event was taken in, which with `whole` was the last of the past.
    pub(super) fn one_more(&mut self, whole: bool) {
        if self.unread.past == 1 {
            self.glance_is_here();
        }
        let u = &mut self.unread;
        let last = if u.past > 0 {
            u.past -= 1;
            u.past == 0
        } else {
            whole
        };
        if last && self.busy && u.works > 0 {
            self.since = self.now.saturating_sub(std::mem::take(&mut u.works));
        }
        if !last || u.turns == 0 {
            return;
        }
        let turns = std::mem::take(&mut u.turns) as usize + usize::from(self.busy);
        let said = self.entries.iter().enumerate().rev();
        let mut said = said.filter(|(_, e)| matches!(e.body, Body::User(_)));
        let from = said.nth(turns - 1).map_or(0, |(i, _)| i + 1);
        self.news_from(from);
    }

    /// The turn is over.
    pub(super) fn over(&mut self) {
        self.unread.over |= self.unread.left.is_some();
    }

    /// Something was said to it from here on.
    pub(super) fn all_seen(&mut self) {
        self.unread.new = None;
    }

    /// Marks the session that is chosen in the list as unread, or as read.
    pub fn turn_unread(&mut self) -> bool {
        let Some((session, on)) = self.menu.as_mut().and_then(Menu::turn_unread) else {
            return false;
        };
        self.ask(Ask::Unread { session, on });
        true
    }

    /// Marks this session as unread, until the user comes back to it.
    pub fn mark_unread(&mut self) {
        self.unread.held = true;
        let session = self.session.clone();
        self.ask(Ask::Unread { session, on: true });
        self.flash("Marked as unread, until you come back to it.");
    }
}
