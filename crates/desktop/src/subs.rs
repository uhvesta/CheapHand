//! What belongs to a session and can be opened: the changes that its agent sent for review, its
//! sub-agents, and the chats beside it. Each has a line under the session in the tree, so that one
//! press goes from any of them to any other. What is open in the window is a [`Where`].

use cheaphand_protocol::{Attachment, Review, SessionEntry, Stands as Said, Thread};
use cheaphand_text::first_line;

use crate::aside::{Page, PageOf, Reading};
use crate::beside::{Stands, What};
use crate::desk::{Action, Desk, Talk};
use crate::tree::At;

/// So many pages stay as they were left.
pub(crate) const KEPT: usize = 8;

/// What of a session is meant.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum Of {
    /// Its own conversation.
    #[default]
    Talk,
    /// A change that was sent for review, by its attachment.
    Review(u64),
    Beside(What),
}

/// Whose turn it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Turn {
    You,
    Agent,
    Done,
    /// Nobody's: it is there to go on with.
    Rests,
}

/// A line under a session.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Sub {
    pub session: String,
    pub cwd: String,
    pub of: Of,
    pub title: String,
    pub turn: Turn,
    /// There is something in it that its user hasn't seen.
    pub new: bool,
    /// How far it stands under the session, and then in the tree.
    pub depth: usize,
    /// It is what the window shows, or what stands beside the conversation there.
    pub front: bool,
}

impl Sub {
    /// What goes there.
    pub fn go(&self) -> Action {
        Action::Into {
            session: self.session.clone(),
            cwd: self.cwd.clone(),
            of: self.of.clone(),
        }
    }

    pub const fn icon(&self) -> &'static str {
        match self.of {
            Of::Review(_) => "pull",
            Of::Beside(What::Agent(_)) => "bot",
            _ => "comment",
        }
    }
}

/// Where the user is, to go back there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Where {
    talk: u64,
    session: String,
    cwd: String,
    page: Option<PageOf>,
    beside: Option<What>,
}

/// Where a session is that is open in no place here.
const NOWHERE: u64 = 0;

impl Talk {
    /// The comments on what is checked out there.
    fn notes_on<'a>(&'a self, root: &'a str) -> impl Iterator<Item = &'a Thread> {
        let own = std::path::Path::new(&self.chat.cwd).starts_with(root);
        let on = move |t: &&Thread| t.root == root || own && t.root.is_empty();
        self.chat.notes.iter().filter(on)
    }

    fn turn_of(&self, k: &crate::beside::Kid) -> Turn {
        match self.stands(k) {
            Stands::Asks => Turn::You,
            Stands::Works => Turn::Agent,
            Stands::Done => Turn::Done,
        }
    }
}

impl Desk {
    /// The lines under a session. Of the one in view that is all that isn't done with; of another
    /// what is new to its user. Those among `held` stay in any case.
    pub fn subs(&self, session: &str, cwd: &str, held: &[At]) -> Vec<Sub> {
        let shows = self.archive.is_none() && self.settings.is_none() && !self.plan.inbox;
        let t = self.talks.iter().find(|t| t.chat.session == session);
        let here = t.filter(|t| t.id == self.front && shows);
        let page = self.page.as_ref().filter(|_| here.is_some()).map(|p| &p.of);
        let sub = |of: Of, title: String, turn: Turn| Sub {
            session: session.to_owned(),
            cwd: cwd.to_owned(),
            of,
            title,
            turn,
            new: false,
            depth: 1,
            front: false,
        };
        let stays = |of: &Of| held.iter().any(|h| h.session == session && h.of == *of);
        let mut out = Vec::new();
        for (a, r) in self.reviews_of(session) {
            let front = page == Some(&PageOf::Review(a.id));
            let of = Of::Review(a.id);
            if front || !r.done && (here.is_some() || r.new) || stays(&of) {
                out.push(Sub {
                    front,
                    new: r.new,
                    ..sub(of, a.name.clone(), turn(a, r, t))
                });
            }
        }
        let Some(t) = t else { return out };
        let there = here.is_some();
        let beside = t.beside.as_ref().filter(|_| there && page.is_none());
        let beside = beside.map(|b| &b.what);
        for (depth, k) in t.family() {
            if self.handed(&k.call).is_some() {
                // It is a session, which has a line of its own.
                continue;
            }
            let of = Of::Beside(What::Agent(k.call.clone()));
            let on = matches!(beside, Some(What::Agent(call)) if *call == k.call);
            let turn = t.turn_of(k);
            // Those that are done stay until the turn is over, so that nothing moves meanwhile.
            if on || there && (t.chat.busy || turn != Turn::Done) || stays(&of) {
                out.push(Sub {
                    depth: depth + 1,
                    front: on,
                    ..sub(of, first_line(&k.task, 90), turn)
                });
            }
        }
        for b in t.beside.iter().chain(&t.kept) {
            let title = match &b.what {
                What::Side => "Side chat".to_owned(),
                What::Intent => "Intent".to_owned(),
                What::Kind(s) => s.title(),
                What::Agent(_) => continue,
            };
            let on = beside == Some(&b.what);
            let turn = match () {
                () if !b.chat.questions.is_empty() => Turn::You,
                () if b.chat.busy => Turn::Agent,
                () => Turn::Rests,
            };
            let of = Of::Beside(b.what.clone());
            if on || there && b.chat.has_talk() || stays(&of) {
                out.push(Sub {
                    front: on,
                    ..sub(of, title, turn)
                });
            }
        }
        out
    }

    /// The session that the call `call` of the one in view handed something off to.
    pub(crate) fn handed(&self, call: &str) -> Option<&SessionEntry> {
        let host = &self.in_view().chat.host;
        let is = |s: &&SessionEntry| s.how == "handed" && s.call == call && s.host == *host;
        self.sessions.iter().find(is)
    }

    /// What shows what that call handed off.
    pub(crate) fn to_handed(&self, call: &str) -> Action {
        match self.handed(call) {
            Some(s) => Action::Go {
                session: s.id.clone(),
                cwd: s.cwd.clone(),
            },
            None => Action::Beside(Some(What::Agent(call.to_owned()))),
        }
    }

    /// The changes that were sent for review in a session, the latest first.
    pub fn reviews_of(&self, session: &str) -> impl Iterator<Item = (&Attachment, &Review)> {
        let all = self.about(session).attachments.iter();
        all.filter_map(|a| Some((a, a.review.as_deref()?)))
    }

    /// Shows a page, or none. The one that was there stays as it was left, for the next time.
    pub(crate) fn turn_to(&mut self, page: Option<Page>) {
        let front = self.front;
        if let Some(was) = self.page.take()
            && matches!(was.state, Reading::There(_))
        {
            self.pages.retain(|(t, p)| (*t, &p.of) != (front, &was.of));
            self.pages.push((front, was));
            let old = self.pages.len().saturating_sub(KEPT);
            self.pages.drain(..old);
        }
        self.page = page.map(|mut new| {
            let is = |(t, p): &(u64, Page)| (*t, &p.of) == (front, &new.of);
            if let Some(at) = self.pages.iter().position(is) {
                // It is read again all the same. Until then this is better than nothing.
                let (_, had) = self.pages.remove(at);
                (new.state, new.read) = (had.state, had.read);
            }
            new
        });
    }

    pub(crate) fn place(&self) -> Where {
        let t = self.in_view();
        Where {
            talk: t.id,
            session: t.chat.session.clone(),
            cwd: t.chat.cwd.clone(),
            page: self.page.as_ref().map(|p| p.of.clone()),
            beside: t.beside.as_ref().map(|b| b.what.clone()),
        }
    }

    /// Remembers where the user came from, once they are elsewhere.
    pub(crate) fn mind_place(&mut self) {
        let now = self.place();
        let went = |p: &Where| (p.talk, &p.page, &p.beside) != (now.talk, &now.page, &now.beside);
        if went(&self.here) {
            self.was = std::mem::replace(&mut self.here, now);
        } else {
            // A fork takes the place of its session, which goes on without a place then.
            let before = self.in_view().chat.before().map(str::to_owned);
            let left = before.filter(|b| *b == self.here.session && *b != now.session);
            // It may have got its session since.
            let was = std::mem::replace(&mut self.here, now);
            if left.is_some() {
                self.was = Where {
                    talk: NOWHERE,
                    ..was
                };
            }
        }
    }

    /// What goes back to where the user was before, or out of a page that is about no session.
    pub(crate) fn way_back(&self) -> Vec<Action> {
        let away = self.archive.is_some() || self.settings.is_some() || self.plan.inbox;
        let p = if away { &self.here } else { &self.was };
        let Some(t) = self.talk(p.talk) else {
            let of = match (&p.page, &p.beside) {
                (Some(PageOf::Review(id)), _) => Of::Review(*id),
                (_, Some(what)) if what.side().is_some() => Of::Beside(what.clone()),
                _ => Of::Talk,
            };
            let (session, cwd) = (p.session.clone(), p.cwd.clone());
            let go = Action::Into { session, cwd, of };
            return if p.session.is_empty() {
                vec![]
            } else {
                vec![go]
            };
        };
        let mut out = vec![Action::Front(t.id), Action::Beside(p.beside.clone())];
        out.extend(p.page.as_ref().and_then(|of| {
            Some(match of {
                PageOf::Review(id) => Action::Review(*id),
                PageOf::Checkout(root) => Action::Checkout(root.clone()),
                PageOf::Turn(key) => Action::Changes(*key),
                PageOf::Session => Action::SessionChanges,
                PageOf::Pull(id) => {
                    let all = &self.about(&p.session).attachments;
                    let attachment = all.iter().find(|a| a.id == *id)?.clone();
                    let again = false;
                    Action::Pull { attachment, again }
                }
            })
        }));
        out
    }
}

/// Whose turn it is with a review. What its session says is known only where that is open.
fn turn(a: &Attachment, r: &Review, t: Option<&Talk>) -> Turn {
    let answers = |t: &Talk| {
        let has = |n: &Thread| n.stands == Said::Sent;
        t.chat.busy && t.notes_on(&a.target).any(has)
    };
    match () {
        () if r.done => Turn::Done,
        () if t.is_some_and(answers) => Turn::Agent,
        () => Turn::You,
    }
}
