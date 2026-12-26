//! Chats beside a session: they are in no list, and are kept, so that whoever opens one again finds
//! what was said in it.

use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_core::{
    Bounds, Start, Word, conversation_path, keep_draft, load_session, put_beside, said_path,
    sessions_beside, told_in,
};
use cheaphand_protocol::{Command, IntentTo, OpenSession, RpcError};

use crate::hub::Hub;
use crate::live::Live;
use crate::tree;

/// The session that this one is a chat beside, and what for.
pub(crate) fn beside_of(home: &Path, s: &Start) -> Option<(String, String)> {
    if !s.side.is_empty() {
        return Some((s.maker.clone(), s.side.clone()));
    }
    let o = load_session(home, &s.resume)?.origin;
    o.is_beside().then_some((o.from, o.how))
}

impl Hub {
    pub(crate) fn is_beside(&self, id: &str, main: &str) -> bool {
        let of = self.live.get(id).and_then(|l| l.beside.as_ref());
        of.is_some_and(|b| b.0 == main)
    }

    /// What an open session lets happen, or the one with the engine that it is on.
    pub(crate) fn bounds_of(&self, id: &str) -> Option<&Bounds> {
        let l = self.live.get(id)?;
        match &l.handed {
            Some(h) => self.live.get(&h.main).map(|l| &l.bounds),
            None => Some(&l.bounds),
        }
    }

    /// Tells the chats beside this session, and beside those on its engine, what it lets happen by
    /// now.
    pub(crate) fn hold_beside(&self, main: &str) {
        let of = |id: &str| {
            let handed = self.live.get(id).and_then(|l| l.handed.as_ref());
            id == main || handed.is_some_and(|h| h.main == main)
        };
        let Some(b) = self.bounds_of(main) else {
            return;
        };
        let all = self.live.values();
        for l in all.filter(|l| l.beside.as_ref().is_some_and(|b| of(&b.0))) {
            // One that has ended does nothing.
            let _ = l.words.send(Word::Bounds(b.clone()));
        }
    }

    /// A rewind goes on as another session, and the chats beside the one it left behind go along.
    pub(crate) fn take_along(&mut self, main: &str) {
        let home = &self.s.home;
        let left = tree::left_to(home, main);
        if left.is_empty() {
            return;
        }
        for (id, l) in &mut self.live {
            if let Some(b) = l.beside.as_mut().filter(|b| left.contains(&b.0)) {
                main.clone_into(&mut b.0);
                let _ = put_beside(home, id, main);
            }
        }
        self.hold_beside(main);
        for s in sessions_beside(home) {
            if left.contains(&s.origin.from) {
                // Without it the chat only stays where it was.
                let _ = put_beside(home, &s.id, main);
            }
        }
    }

    /// A rewind was taken back, so this session has again what went along with it. It may still be
    /// open and know how that was before.
    pub(crate) fn went_back(&mut self, session: &str) {
        self.take_along(session);
        self.has_intent(session);
        let live = self.live.get(session);
        let (open, works) = (live.is_some(), live.is_some_and(Live::working));
        if !works {
            self.reviews.remove(session);
        }
        if open && !works {
            self.know_reviews(session);
        }
        self.announce();
    }

    /// Whoever asks for the chat beside a session gets the one there is, or a new one that goes
    /// by what holds there.
    pub(crate) fn beside(&self, mut o: OpenSession) -> Result<OpenSession, RpcError> {
        if o.beside.is_empty() {
            return Ok(o);
        }
        if !o.resume.is_empty() {
            let of = load_session(&self.s.home, &o.resume).map(|s| s.origin);
            return match of {
                Some(of) if !of.is_beside() || of.from != o.beside => {
                    Err(RpcError::failed("That chat is beside another session."))
                }
                _ => Ok(o),
            };
        }
        if o.side.is_empty() {
            "side".clone_into(&mut o.side);
        }
        let home = &self.s.home;
        let main = self.live.get(&o.beside);
        let saved = load_session(home, &o.beside);
        if main.is_none() && saved.is_none() {
            return Err(RpcError::failed(format!(
                "There is no session {}.",
                o.beside
            )));
        }
        if self.is_side(&o.beside) {
            return Err(RpcError::failed(
                "This is a chat beside a session already, and there is none beside it.",
            ));
        }
        if !o.anew
            && let Some(id) = self.chat_beside(&o)
        {
            // It keeps the model that it had, and what may run there.
            o.model.clear();
            o.effort.clear();
            o.permissions = None;
            o.resume = id;
            return Ok(o);
        }
        // As much runs without asking as in the session, unless something else is wanted. One in which
        // nothing was said yet isn't written down.
        let live = main.and_then(Live::permissions);
        let known = saved.as_ref().and_then(|s| s.permissions);
        o.permissions = o.permissions.or(live).or(known);
        if let Some(s) = saved.filter(|_| o.like_model.is_empty()) {
            (o.like_model, o.like_effort) = (s.model, s.effort);
        }
        if o.cwd.is_empty() {
            o.parent.clone_from(&o.beside);
            let cwd = self.folder_for(&o)?;
            o.cwd = cwd.display().to_string();
            o.parent.clear();
        }
        if o.env.is_empty()
            && let Some(l) = main
        {
            o.env.clone_from(&l.env);
        }
        Ok(o)
    }

    /// The chat of that kind that was used last there.
    pub(crate) fn chat_beside(&self, o: &OpenSession) -> Option<String> {
        let fits = |b: &(String, String)| b.0 == o.beside && b.1 == o.side;
        // The others belong to a comment on a change.
        let mut known = sessions_beside(&self.s.home);
        known.retain(|k| k.about.as_os_str().is_empty());
        // One in which nothing was said yet is known only here.
        let new = self.live.iter().find(|(id, l)| {
            l.open()
                && !self.questions.contains_key(*id)
                && l.beside.as_ref().is_some_and(fits)
                && !known.iter().any(|k| k.id == **id)
        });
        let last = || {
            let mut of = known
                .iter()
                .filter(|k| k.origin.from == o.beside && k.origin.how == o.side);
            of.next().map(|k| k.id.clone())
        };
        new.map(|n| n.0.clone()).or_else(last)
    }

    fn is_side(&self, id: &str) -> bool {
        match self.live.get(id) {
            Some(l) => l.beside.is_some(),
            None => load_session(&self.s.home, id).is_some_and(|s| s.origin.is_beside()),
        }
    }

    /// Those, and the chats beside them.
    pub(crate) fn with_beside(&self, mut ids: Vec<String>) -> Vec<String> {
        let live = self.live.iter().filter_map(|(id, l)| {
            let b = l.beside.as_ref()?;
            Some((id.clone(), b.0.clone()))
        });
        let known = sessions_beside(&self.s.home);
        let known = known.into_iter().map(|s| (s.id, s.origin.from));
        for (id, main) in live.chain(known).collect::<Vec<_>>() {
            if ids.contains(&main) && !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }

    /// Writes down what was said in the session for the chat `id` beside it, which is about to be
    /// asked something.
    pub(crate) fn write_said(&self, id: &str) {
        if let Some((main, _)) = self.live.get(id).and_then(|l| l.beside.as_ref()) {
            self.write_down_to(main, said_path(&self.s.home, id));
        }
    }

    /// Writes what was said in the session `main` to a file for another one.
    pub(crate) fn write_down_to(&self, main: &str, at: PathBuf) {
        if let Some(dir) = at.parent() {
            let _ = fs::create_dir_all(dir);
        }
        // Without it the chat only knows less.
        let _ = match self.live.get(main) {
            Some(l) => fs::write(at, told_in(&l.log())),
            None => fs::copy(conversation_path(&self.s.home, main), at).map(|_| ()),
        };
    }

    /// What a chat worked out belongs to the session it is beside.
    pub(crate) fn pass_draft(&self, id: &str, draft: &str) {
        let Some((main, _)) = self.live.get(id).and_then(|l| l.beside.as_ref()) else {
            return;
        };
        let c = Command::Intent {
            to: IntentTo::Draft,
            text: draft.to_owned(),
        };
        let to = self.live.get(main).and_then(|l| l.commands.as_ref());
        if to.is_none_or(|t| t.send(c).is_err()) {
            let _ = keep_draft(&self.s.home, main, draft);
        }
    }
}
