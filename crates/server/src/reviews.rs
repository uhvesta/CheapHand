//! Changes that agents sent their users for review: they are taken in beside the session, and read
//! when somebody opens one.

use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_core::{
    Env, checkouts, is_rb_submit, now_ms, rb_reviews, review, sends_of, session_dir, take_sends,
    write_whole,
};
use cheaphand_protocol::{Event, Happened, Reviewed, RpcError, Sent};

use crate::hub::{Hub, Note};
use crate::tree;

/// Largest change that is kept as it was sent.
const MOST_KEPT: usize = 4 << 20;

/// How the change was when it was sent, for when its checkout is gone.
fn kept_at(home: &Path, session: &str, id: u64) -> PathBuf {
    let name = format!("{id}.json");
    session_dir(home, session).join("reviews").join(name)
}

/// Takes in what a session's commands left, and with `rb` what review-base has of its checkouts.
/// Whether there was something.
fn take(home: &Path, env: &Env, session: &str, cwd: &str, rb: bool) -> bool {
    let mut all: Vec<Sent> = take_sends(&sends_of(home, session));
    if rb {
        all.extend(rb_reviews(env, &checkouts(Path::new(cwd))));
    }
    let mut any = false;
    for s in all {
        let now = review(Path::new(&s.root), &s.branch, &s.base);
        let Ok(id) = tree::sent(home, session, s, now_ms()) else {
            continue;
        };
        any = true;
        if let Ok(now) = now
            && now.diff.len() <= MOST_KEPT
        {
            let at = kept_at(home, session, id);
            let _ = at.parent().map(fs::create_dir_all);
            let _ = write_whole(&at, &serde_json::to_string(&now).unwrap_or_default());
        }
    }
    any
}

/// The change of a review as it is now, or as it was when it was sent.
pub(crate) fn read(home: &Path, session: &str, id: u64) -> Result<Reviewed, RpcError> {
    let gone = || RpcError::failed("That review isn't there any more.");
    let (root, r) = tree::review_of(home, session, id).ok_or_else(gone)?;
    match review(Path::new(&root), &r.branch, &r.base) {
        Ok(now) => Ok(now),
        Err(why) => {
            let kept = fs::read(kept_at(home, session, id)).ok();
            let kept = kept.and_then(|k| serde_json::from_slice::<Reviewed>(&k).ok());
            let kept = kept.ok_or_else(|| RpcError::failed(why))?;
            Ok(Reviewed { kept: true, ..kept })
        }
    }
}

impl Hub {
    /// Looks for a review once a command of a session's agent is done.
    pub(crate) fn mind_reviews(&mut self, session: &str, h: &Happened) {
        let rb = match &h.event {
            Event::ToolStart { id, tool, args } if tool == "bash" && is_rb_submit(args) => {
                self.submits.insert(id.clone());
                return;
            }
            Event::ToolEnd { id, ok, .. } => self.submits.remove(id) && *ok,
            Event::Idle { .. } => false,
            _ => return,
        };
        if !rb && !sends_of(&self.s.home, session).exists() {
            return;
        }
        let Some(l) = self.live.get(session) else {
            return;
        };
        let (cwd, env) = (l.cwd.clone(), l.env.clone());
        let (home, session) = (self.s.home.clone(), session.to_owned());
        let notes = self.notes.clone();
        tokio::task::spawn_blocking(move || {
            if take(&home, &env, &session, &cwd, rb) {
                let _ = notes.send(Note::Changed);
            }
        });
    }
}
