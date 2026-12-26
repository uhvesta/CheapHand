//! What is kept about sessions for the people who own them: their place in the tree, where they
//! stand, and what goes with them. The model is told of none of it but the instructions that a session
//! has of its own.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use cheaphand_core::{
    HANDED, SessionInfo, goes_on_in, left_for, list_sessions, load_about, load_session, losses,
    notes_path, now_ms, read_about, save_about, sessions_beside, spaces_left,
};
use cheaphand_protocol::{
    About, AboutChange, Archived, AttachmentKind, Losses, OwnPrompt, PullOf, Review, RpcError,
    Sent, Standing, Went, Why, pull_of,
};

/// Held while something kept about a session is read, changed and written again.
fn hold() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The session that this one stands under now, if a rewind left the one that it stood under.
pub(crate) fn moved<'a>(
    next: &HashMap<&'a str, &'a str>,
    s: &SessionInfo,
    a: &About,
) -> Option<&'a str> {
    let at = match a.parent.as_str() {
        "" if s.origin.how == "rewind" => return None,
        "" => s.origin.from.as_str(),
        p => p,
    };
    goes_on_in(next, at).filter(|n| *n != s.id)
}

/// Those in whose place this one goes on since a rewind, or since one was taken back.
pub(crate) fn left_to(home: &Path, id: &str) -> Vec<String> {
    let all = list_sessions(home);
    let next = left_for(&all);
    let to = |s: &&&str| goes_on_in(&next, s) == Some(id);
    next.keys().filter(to).map(|s| (*s).to_owned()).collect()
}

/// Where each session that was left by a rewind goes on.
pub(crate) fn goes_on(home: &Path) -> HashMap<String, String> {
    let all = list_sessions(home);
    let next = left_for(&all);
    let to = |s: &&str| Some(((*s).to_owned(), goes_on_in(&next, s)?.to_owned()));
    next.keys().filter_map(to).collect()
}

/// The saved sessions and what is kept about each.
struct Tree {
    all: Vec<(SessionInfo, About)>,
}

impl Tree {
    fn read(home: &Path) -> Self {
        let all = list_sessions(home).into_iter();
        Self {
            all: all
                .map(|s| (load_about(home, &s.id), s))
                .map(|(a, s)| (s, a))
                .collect(),
        }
    }

    fn get(&self, id: &str) -> Option<&(SessionInfo, About)> {
        self.all.iter().find(|s| s.0.id == id)
    }

    fn title(&self, id: &str) -> String {
        let t = self.get(id).map(|s| s.0.title.clone());
        t.unwrap_or_else(|| "a session that is gone".to_owned())
    }

    /// Which session each stands under.
    fn up(&self) -> HashMap<&str, &str> {
        let next = left_for(self.all.iter().map(|s| &s.0));
        let up = self.all.iter().filter_map(|(s, a)| {
            let parent = match a.parent.as_str() {
                "-" => return None,
                p => match moved(&next, s, a) {
                    Some(now) => now,
                    None if p.is_empty() => s.origin.from.as_str(),
                    None => p,
                },
            };
            self.get(parent)?;
            Some((s.id.as_str(), parent))
        });
        up.collect()
    }

    /// It and all under it.
    fn family<'a>(&'a self, id: &'a str) -> Vec<&'a str> {
        let up = self.up();
        let under = |s: &str| {
            let mut seen = HashSet::new();
            let mut at = s;
            loop {
                if at == id {
                    return true;
                }
                match up.get(at) {
                    Some(p) if seen.insert(at) => at = p,
                    _ => return false,
                }
            }
        };
        let ids = self.all.iter().map(|s| s.0.id.as_str());
        let mut out: Vec<_> = ids.filter(|s| *s != id && under(s)).collect();
        out.insert(0, id);
        out
    }
}

fn save(home: &Path, id: &str, a: &About) -> Result<(), RpcError> {
    let wrong = |e| RpcError::failed(format!("What is kept about it can't be saved: {e}."));
    save_about(home, id, a).map_err(wrong)
}

/// What is kept about it, for a change.
fn kept(home: &Path, id: &str) -> Result<About, RpcError> {
    let wrong = |e| RpcError::failed(format!("What is kept about it can't be read: {e}."));
    read_about(home, id).map_err(wrong)
}

/// Makes one change. `live` says that the session is open, and so may not be saved yet.
pub(crate) fn change(home: &Path, id: &str, live: bool, c: AboutChange) -> Result<About, RpcError> {
    let _held = hold();
    let t = Tree::read(home);
    let known = t.get(id).is_some();
    if !known && !live {
        return Err(RpcError::failed(format!("There is no session {id}.")));
    }
    match &c {
        AboutChange::Move { parent } if !matches!(parent.as_str(), "" | "-") => {
            if t.get(parent).is_none() {
                return Err(RpcError::failed(format!("There is no session {parent}.")));
            }
            if t.family(id).contains(&parent.as_str()) {
                return Err(RpcError::failed(
                    "A session can't stand under itself, or under one that stands under it.",
                ));
            }
        }
        AboutChange::Link { session, .. } => {
            if session == id {
                return Err(RpcError::failed("A session can't be linked to itself."));
            }
            if t.get(session).is_none() {
                return Err(RpcError::failed(format!("There is no session {session}.")));
            }
        }
        _ => {}
    }
    let mut a = kept(home, id)?;
    a.apply(c, now_ms(), |s| t.title(s))
        .map_err(RpcError::bad)?;
    save(home, id, &a)?;
    Ok(a)
}

/// Gives a session instructions of its own, and says which it had. What the user had to do with is
/// left to them.
pub(crate) fn instruct(home: &Path, id: &str, new: OwnPrompt) -> Result<OwnPrompt, String> {
    let _held = hold();
    let mut a = kept(home, id).map_err(|e| e.message)?;
    if a.prompt.theirs {
        return Err("The user has changed its instructions.".to_owned());
    }
    let was = std::mem::replace(&mut a.prompt, new);
    save(home, id, &a).map_err(|e| e.message)?;
    Ok(was)
}

/// One more turn of it is over that nobody saw. Without that being written down it only shows as
/// read.
pub(crate) fn unread(home: &Path, id: &str) {
    let _held = hold();
    let Ok(mut a) = kept(home, id) else {
        return;
    };
    if a.unread == 0 {
        (a.unread, a.turns) = (now_ms(), 0);
    }
    a.turns += 1;
    let _ = save_about(home, id, &a);
}

/// Takes in a change that the session's agent sent for review, and says which attachment it is.
pub(crate) fn sent(home: &Path, id: &str, s: Sent, now: u64) -> Result<u64, RpcError> {
    let _held = hold();
    let mut a = kept(home, id)?;
    let which = a.sent(s, now);
    save(home, id, &a)?;
    Ok(which)
}

/// The checkout of a review, and what is known of it.
pub(crate) fn review_of(home: &Path, session: &str, id: u64) -> Option<(String, Review)> {
    let mut all = load_about(home, session).attachments.into_iter();
    let a = all.find(|a| a.id == id)?;
    Some((a.target, *a.review?))
}

/// The checkouts of a session's reviews that are in review-base, each with its number there.
pub(crate) fn in_review_base(home: &Path, session: &str) -> Vec<(String, u64)> {
    let all = load_about(home, session).attachments.into_iter();
    let mut all: Vec<_> = all
        .filter_map(|a| Some((a.target, a.review?.rb?.number)))
        .collect();
    all.sort();
    all.dedup();
    all
}

/// Its user is through with the reviews that were closed in review-base since they were sent, each
/// with its number and when that was. Whether something is different now.
pub(crate) fn closed(home: &Path, id: &str, all: impl Iterator<Item = (u64, u64)>) -> bool {
    let all: Vec<_> = all.collect();
    let _held = hold();
    let Ok(mut a) = kept(home, id) else {
        return false;
    };
    let is = |r: &Review| {
        let rb = r.rb.as_ref().map(|rb| rb.number);
        !r.done && { all.iter() }.any(|(n, at)| rb == Some(*n) && *at >= r.sent)
    };
    let over = a
        .attachments
        .iter()
        .filter(|a| a.review.as_deref().is_some_and(is));
    let over: Vec<u64> = over.map(|a| a.id).collect();
    for id in &over {
        let dealt = AboutChange::Dealt { id: *id, on: true };
        let _ = a.apply(dealt, now_ms(), |_| String::new());
    }
    !over.is_empty() && save(home, id, &a).is_ok()
}

/// The agent answered comments on this review, so that there is something to look at again. Whether
/// that is news.
pub(crate) fn answered(home: &Path, id: &str, which: u64) -> bool {
    let _held = hold();
    let Ok(mut a) = kept(home, id) else {
        return false;
    };
    let mut all = a.attachments.iter_mut().filter(|a| a.id == which);
    let Some(r) = all.find_map(|a| a.review.as_mut().filter(|r| (!r.new || r.told) && !r.done))
    else {
        return false;
    };
    (r.new, r.told) = (true, false);
    save(home, id, &a).is_ok()
}

/// Whether no other session sent the review with that number later: comments go to the one that did
/// last. One that was left at a rewind gets none: it shares its reviews with the one that goes on.
pub(crate) fn sent_last(home: &Path, session: &str, number: u64) -> bool {
    let when = |a: About| {
        let all = a.attachments.into_iter().filter_map(|a| a.review);
        let all = all.filter(|r| r.rb.as_ref().is_some_and(|rb| rb.number == number));
        all.map(|r| r.sent).max()
    };
    let own = when(load_about(home, session));
    let all = list_sessions(home);
    let left = left_for(&all);
    let mut others = all.iter().filter(|s| s.id != session);
    !left.contains_key(session)
        && others.all(|s| left.contains_key(&*s.id) || when(load_about(home, &s.id)) <= own)
}

/// Whether another session goes on in the place of this one.
pub(crate) fn is_left(home: &Path, id: &str) -> bool {
    left_for(&list_sessions(home)).contains_key(id)
}

/// The user wrote in a session that an agent made. If it was put away it is back.
pub(crate) fn wrote(home: &Path, id: &str) {
    let _held = hold();
    let Ok(mut a) = kept(home, id) else {
        return;
    };
    if a.wrote {
        return;
    }
    a.wrote = true;
    if a.standing == Standing::Archived {
        let standing = a.was;
        let _ = a.apply(AboutChange::Stand { standing }, now_ms(), |_| String::new());
    }
    // Without it the session may be put away once more.
    let _ = save_about(home, id, &a);
}

/// Puts away what the sessions in `over` handed off, with all under it, that gave its result before
/// the turn began that is over there, and that nobody ever did anything with. `used` are those that somebody looks at, or that aren't done.
/// Whether there was any.
pub(crate) fn tidy(home: &Path, over: &[(String, u64)], used: &[String]) -> bool {
    let _held = hold();
    let t = Tree::read(home);
    let idle = |s: &str| {
        let Some((info, a)) = t.get(s) else {
            return false;
        };
        let commented = notes_path(home, s).exists();
        info.origin.how == HANDED && a.is_untouched() && !commented && !used.iter().any(|u| u == s)
    };
    let began: HashMap<_, _> = over.iter().map(|(id, at)| (id, *at)).collect();
    let over = t.all.iter().filter(|(s, a)| {
        // One that somebody brought back stays.
        s.origin.done
            && began.get(&s.origin.from).is_some_and(|at| s.used < *at)
            && a.past.is_empty()
            && a.standing == Standing::Open
            && a.is_untouched()
    });
    let mut any = false;
    for (s, _) in over {
        let family = t.family(&s.id);
        if !family.iter().all(|f| idle(f)) {
            continue;
        }
        for f in family {
            let Ok(mut a) = kept(home, f) else { continue };
            let away = AboutChange::Stand {
                standing: Standing::Archived,
            };
            let done = a.standing == Standing::Archived
                || a.apply(away, now_ms(), |s| t.title(s)).is_ok()
                    && save_about(home, f, &a).is_ok();
            any |= done;
        }
    }
    any
}

/// Its user has seen it. `true` if there was something unread.
pub(crate) fn read(home: &Path, id: &str) -> bool {
    let _held = hold();
    let Ok(mut a) = kept(home, id) else {
        return false;
    };
    if a.unread == 0 && a.says.is_none() {
        return false;
    }
    (a.unread, a.turns, a.says) = (0, 0, None);
    save_about(home, id, &a).is_ok()
}

/// An agent that worked by itself came to an end there, and nobody saw it.
pub(crate) fn says(home: &Path, id: &str, why: Why) {
    let _held = hold();
    let Ok(mut a) = kept(home, id) else {
        return;
    };
    a.says = Some(Box::new(why));
    // Without it the session only shows as unread.
    let _ = save_about(home, id, &a);
}

/// Its agent gets what its user says of what it sent for review from these checkouts. A comment
/// without one is on that of the session.
pub(crate) fn told(home: &Path, id: &str, roots: &[String]) {
    let own = load_session(home, id).filter(|_| roots.iter().any(String::is_empty));
    let is = |at: &str| {
        roots.iter().any(|r| r == at) || own.as_ref().is_some_and(|s| s.cwd.starts_with(at))
    };
    mark(home, id, |at, r| {
        if is(at) {
            (r.new, r.told) = (false, true);
        }
    });
}

/// Its user is through with all that it sent for review.
pub(crate) fn through(home: &Path, id: &str) {
    mark(home, id, |_, r| (r.new, r.done) = (false, true));
}

fn mark(home: &Path, id: &str, how: impl Fn(&str, &mut Review)) {
    let _held = hold();
    let Ok(mut a) = kept(home, id) else {
        return;
    };
    let mut new = false;
    let reviews = a.attachments.iter_mut();
    for (at, r) in reviews.filter_map(|a| Some((a.target.as_str(), a.review.as_mut()?))) {
        let was = r.clone();
        how(at, r);
        new |= was != *r;
    }
    if new {
        let _ = save_about(home, id, &a);
    }
}

/// Puts a session away with all under it, or brings them back. `busy` are those at work or
/// waiting, by their ids.
pub(crate) fn archive(
    home: &Path,
    id: &str,
    on: bool,
    force: bool,
    busy: &[String],
) -> Result<Archived, RpcError> {
    let _held = hold();
    let t = Tree::read(home);
    if t.get(id).is_none() {
        return Err(RpcError::failed(format!("There is no session {id}.")));
    }
    if let Some(w) = t.get(id).and_then(|s| s.1.went.as_ref()).filter(|_| !on) {
        let why = format!("The session was moved to {}, and goes on there.", w.to);
        return Err(RpcError::failed(why));
    }
    let family = t.family(id);
    let mut out = Archived::default();
    if on && !force {
        let at_work = family.iter().filter(|s| busy.iter().any(|b| b == *s));
        out.busy = at_work.map(|s| t.title(s)).collect();
        if !out.busy.is_empty() {
            return Ok(out);
        }
    }
    let now = now_ms();
    // One that was put away before the others stays there when they come back.
    let when = |a: &About| {
        let away = |p: &&cheaphand_protocol::Past| p.text.starts_with("Status: Archive");
        a.past.iter().rev().find(away).map(|p| p.at)
    };
    let mine = t.get(id).and_then(|s| when(&s.1));
    for s in family {
        let Some((_, a)) = t.get(s) else { continue };
        let is = a.standing == Standing::Archived;
        if is == on || !on && (when(a) != mine || a.went.is_some()) {
            continue;
        }
        let mut a = kept(home, s)?;
        let standing = if on { Standing::Archived } else { a.was };
        a.apply(AboutChange::Stand { standing }, now, |s| t.title(s))
            .map_err(RpcError::bad)?;
        save(home, s, &a)?;
        out.sessions.push(s.to_owned());
    }
    Ok(out)
}

/// The session and all under it, or it alone.
pub(crate) fn family(home: &Path, id: &str, alone: bool) -> Vec<String> {
    if alone {
        return vec![id.to_owned()];
    }
    let t = Tree::read(home);
    let went = |s: &&str| t.get(s).is_some_and(|s| s.1.went.is_some());
    let all = t.family(id).into_iter();
    all.filter(|s| *s == id || !went(s))
        .map(str::to_owned)
        .collect()
}

/// Puts away what goes on on the machine `to`, whose parcel was `parcel`.
pub(crate) fn leave(home: &Path, parcel: &str, ids: &[String], to: &str) -> Result<(), RpcError> {
    let _held = hold();
    let now = now_ms();
    // The one that was asked for is last: once it is gone, all are.
    for id in ids.iter().rev() {
        let mut a = kept(home, id)?;
        let standing = Standing::Archived;
        a.apply(AboutChange::Stand { standing }, now, |_| String::new())
            .map_err(RpcError::bad)?;
        a.went = Some(Went {
            to: to.to_owned(),
            at: now,
            parcel: parcel.to_owned(),
        });
        save(home, id, &a)?;
    }
    Ok(())
}

/// Has a session that went elsewhere go on here as it was, with those that went with it. Says which
/// these are, and their parcel.
pub(crate) fn come_back(home: &Path, id: &str) -> Result<(Vec<String>, String), RpcError> {
    let _held = hold();
    let Some(w) = kept(home, id)?.went else {
        return Err(RpcError::failed("The session didn't go anywhere."));
    };
    let mut out = Vec::new();
    let all = list_sessions(home).into_iter().chain(sessions_beside(home));
    for s in all {
        let mut a = kept(home, &s.id)?;
        if a.went.as_ref().is_none_or(|x| x.parcel != w.parcel) {
            continue;
        }
        let standing = a.was;
        a.apply(AboutChange::Stand { standing }, now_ms(), |_| String::new())
            .map_err(RpcError::bad)?;
        a.went = None;
        save(home, &s.id, &a)?;
        out.push(s.id);
    }
    Ok((out, w.parcel))
}

/// What would go for good with these sessions.
pub(crate) fn lost_with(home: &Path, ids: &[String], open: &[PathBuf]) -> Losses {
    let folders = spaces_left(home, ids, open);
    Losses {
        losses: folders.iter().flat_map(|f| losses(f)).collect(),
        folders: folders.iter().map(|f| f.display().to_string()).collect(),
    }
}

/// Writes down what a session's pull request is like.
pub(crate) fn set_pull(home: &Path, id: &str, pull: &PullOf) -> Result<(), RpcError> {
    let _held = hold();
    let mut a = kept(home, id)?;
    a.pull = Some(pull.clone());
    let about = format!("{} · {}", pull.state, pull.title);
    let url = pull.url();
    for p in a.attachments.iter_mut().filter(|p| p.target == url) {
        about.clone_into(&mut p.about);
    }
    save(home, id, &a)
}

/// Writes how a pull request stands to every session that it is attached to.
pub(crate) fn say_everywhere(home: &Path, url: &str, about: &str) {
    let _held = hold();
    let same = |t: &str| pull_of(t) == pull_of(url);
    for (s, mut a) in Tree::read(home).all {
        let mut new = false;
        for p in &mut a.attachments {
            if p.kind == AttachmentKind::Pull && same(&p.target) && p.about != about {
                about.clone_into(&mut p.about);
                new = true;
            }
        }
        if new {
            let _ = save_about(home, &s.id, &a);
        }
    }
}

#[cfg(test)]
mod tests {
    use cheaphand_core::{edit_session, session_dir, write_session};
    use cheaphand_protocol::Intents;
    use serde_json::json;

    use super::*;
    use crate::intents::whole;

    #[test]
    fn what_cannot_be_read_now_is_not_changed() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let id = write_session(home, "One", Path::new("/w"), "").unwrap();
        // A folder under its name is there and can't be read, for root too.
        std::fs::create_dir(session_dir(home, &id).join("about.json")).unwrap();
        let pin = AboutChange::Pin { on: true };
        let e = change(home, &id, false, pin).unwrap_err();
        assert!(e.message.contains("can't be read"), "{}", e.message);
        assert!(!read(home, &id));
    }

    #[test]
    fn only_the_one_that_goes_on_since_a_rewind_has_the_reviews() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let new = || write_session(home, "One", Path::new("/w"), "").unwrap();
        let (was, now) = (new(), new());
        let about = json!({"attachments": [{"id": 1, "kind": "review", "target": "/w", "name": "Count on",
            "review": {"branch": "b", "sent": 5, "rb": {"number": 7}}}]});
        let about: About = serde_json::from_value(about).unwrap();
        let rewound = |undone| {
            let s = |s: &mut SessionInfo| {
                (s.origin.from, s.origin.how) = (was.clone(), "rewind".to_owned());
                s.origin.undone = undone;
            };
            edit_session(home, &now, s).unwrap();
        };
        for id in [&was, &now] {
            save_about(home, id, &about).unwrap();
        }
        let waits = || {
            let all = whole(home, Intents::default(), Vec::new()).inbox;
            all.into_iter().map(|w| w.session).collect::<Vec<_>>()
        };
        for (undone, on, left) in [(false, &now, &was), (true, &was, &now)] {
            rewound(undone);
            assert_eq!(waits(), [on.as_str()]);
            assert!(sent_last(home, on, 7) && !sent_last(home, left, 7));
            assert!(is_left(home, left) && !is_left(home, on));
        }
    }
}
