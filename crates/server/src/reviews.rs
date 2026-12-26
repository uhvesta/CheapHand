//! Changes that agents sent their users for review: they are taken in beside the session, opened in
//! review-base where that is installed, and read when somebody opens one.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use cheaphand_core::{
    Env, ReviewBase, checkouts, count_changes, is_rb_submit, load_about, now_ms, rb_reviews,
    read_sends, review, sends_of, session_dir, took_send, write_whole,
};
use cheaphand_protocol::{Event, Happened, Reviewed, RpcError, Sent};

use crate::hub::{Hub, Note};
use crate::tree;

/// Largest change that is kept as it was sent.
const MOST_KEPT: usize = 4 << 20;

/// The file that says that the user knows of review-base.
const TOLD: &str = "own/review-base-told";

/// How the change was when it was sent, for when its checkout is gone.
fn kept_at(home: &Path, session: &str, id: u64) -> PathBuf {
    let name = format!("{id}.json");
    session_dir(home, session).join("reviews").join(name)
}

fn kept(home: &Path, session: &str, id: u64) -> Option<Reviewed> {
    serde_json::from_slice(&fs::read(kept_at(home, session, id)).ok()?).ok()
}

/// What there is to look for.
struct Look {
    home: PathBuf,
    env: Env,
    session: String,
    cwd: String,
    /// The agent sent something with review-base's own program.
    rb: bool,
    /// Checkouts in which it answered comments: their reviews are brought up to date.
    answered: Vec<String>,
}

/// What came of it: whether something is new, and what the user is to know.
#[derive(Default)]
struct Took {
    any: bool,
    says: Vec<String>,
}

impl Look {
    /// Takes in what a session's commands left, and with `rb` what review-base has of its checkouts.
    fn take(&self) -> Took {
        // Two that look at the same time would both take the same.
        static ONE: Mutex<()> = Mutex::new(());
        let _held = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut took = Took::default();
        for (file, sent) in read_sends(&sends_of(&self.home, &self.session)) {
            let Some(sent) = sent else {
                took_send(&file, false);
                took.says.push("The agent sent you a change for review, but what it left can't be read. Ask it to send it again.".to_owned());
                continue;
            };
            let sent = self.open(sent, &mut took);
            // It stays there until it is taken in, and is looked at again then.
            if self.keep(sent, &mut took) {
                took_send(&file, true);
            }
        }
        if self.rb {
            for sent in rb_reviews(&self.env, &checkouts(Path::new(&self.cwd))) {
                self.keep(sent, &mut took);
            }
        }
        self.follow(&mut took);
        took
    }

    /// Opens the change in review-base. Without that it only shows on cheaphand's own page.
    fn open(&self, sent: Sent, took: &mut Took) -> Sent {
        let Some(rb) = ReviewBase::find(&self.env) else {
            let told = self.home.join(TOLD);
            if !told.exists() {
                took.says.push("The review is on cheaphand's own page. With review-base installed (brew install uhvesta/tap/rb, or github.com/uhvesta/knowledge-base), reviews open there too, for your browser and your editor.".to_owned());
                let _ = told.parent().map(fs::create_dir_all);
                let _ = fs::write(told, "");
            }
            return sent;
        };
        match rb.submit(&sent, &self.session) {
            Ok(there) => Sent {
                rb: Some(there),
                ..sent
            },
            Err(why) => {
                let why = why.trim_end_matches('.');
                took.says.push(format!(
                    "review-base didn't take the review: {why}. It is on cheaphand's own page."
                ));
                sent
            }
        }
    }

    fn keep(&self, s: Sent, took: &mut Took) -> bool {
        let now = review(Path::new(&s.root), &s.branch, &s.base);
        let id = match tree::sent(&self.home, &self.session, s, now_ms()) {
            Ok(id) => id,
            Err(e) => {
                took.says.push(e.message);
                return false;
            }
        };
        took.any = true;
        if let Ok(now) = now
            && now.diff.len() <= MOST_KEPT
        {
            let at = kept_at(&self.home, &self.session, id);
            let _ = at.parent().map(fs::create_dir_all);
            let _ = write_whole(&at, &serde_json::to_string(&now).unwrap_or_default());
        }
        true
    }

    /// Brings the reviews up to date for which comments were answered, if the agent changed
    /// something then.
    fn follow(&self, took: &mut Took) {
        if self.answered.is_empty() {
            return;
        }
        for a in load_about(&self.home, &self.session).attachments {
            let Some(r) = a.review.filter(|_| self.answered.contains(&a.target)) else {
                continue;
            };
            let root = Path::new(&a.target);
            let (Ok(now), Some(was)) = (
                review(root, &r.branch, &r.base),
                kept(&self.home, &self.session, a.id),
            ) else {
                continue;
            };
            if now.branch != r.branch {
                continue;
            }
            if now.diff == was.diff && now.commits == was.commits {
                took.any |= tree::answered(&self.home, &self.session, a.id);
                continue;
            }
            let (files, add, del) = count_changes(&now.diff);
            let sent = Sent {
                root: a.target,
                branch: r.branch,
                base: r.base,
                files,
                add,
                del,
                ..Sent::default()
            };
            let sent = if r.rb.is_some() {
                self.open(sent, took)
            } else {
                sent
            };
            self.keep(sent, took);
        }
    }
}

/// The change of a review as it is now, or as it was when it was sent.
pub(crate) fn read(home: &Path, session: &str, id: u64) -> Result<Reviewed, RpcError> {
    let gone = || RpcError::failed("That review isn't there any more.");
    let (root, r) = tree::review_of(home, session, id).ok_or_else(gone)?;
    match review(Path::new(&root), &r.branch, &r.base) {
        Ok(now) => Ok(now),
        Err(why) => {
            let kept = kept(home, session, id).ok_or_else(|| RpcError::failed(why))?;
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
        let answered = match h.event {
            Event::Idle { .. } => self.answered_in(session),
            _ => Vec::new(),
        };
        self.look_for_reviews(session, rb, answered);
    }

    /// Takes in what is new, if there may be something. A session without a window may have left
    /// some before it was opened here.
    pub(crate) fn look_for_reviews(&self, session: &str, rb: bool, answered: Vec<String>) {
        if !rb && answered.is_empty() && !sends_of(&self.s.home, session).exists() {
            return;
        }
        let Some(l) = self.live.get(session) else {
            return;
        };
        let look = Look {
            home: self.s.home.clone(),
            env: l.env.clone(),
            session: session.to_owned(),
            cwd: l.cwd.clone(),
            rb,
            answered,
        };
        let notes = self.notes.clone();
        tokio::task::spawn_blocking(move || {
            let Took { any, says } = look.take();
            if any || !says.is_empty() {
                let session = look.session;
                let _ = notes.send(Note::Took { session, any, says });
            }
        });
    }

    /// Reviews of the session were taken in, or something about them went wrong.
    pub(crate) fn took(&mut self, session: &str, any: bool, says: Vec<String>) {
        for text in says {
            self.say(session, Event::Note { text });
        }
        if any {
            self.know_reviews(session);
            self.intents.news = true;
            self.announce();
        }
    }
}
