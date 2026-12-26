//! Whether a key means what the window shows. The tree changes by itself, and a key that is held or was
//! on its way does nothing to what only just came under it.

use cheaphand_protocol::Stage;
use cheaphand_view::{HELD, SETTLED};
use crossterm::event::KeyCode;

use super::foot::is_asked;
use super::{Planner, View};

/// What the keys at the foot are about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct About {
    view: View,
    id: String,
    stage: Option<(Stage, bool)>,
    /// `x` stops it, and doesn't put it away.
    helps: bool,
    /// The question, or since when it waits with something else.
    why: Option<(String, u64)>,
    /// The next `x` puts it away.
    sure: Option<bool>,
}

#[derive(Debug, Default)]
pub(super) struct Seen {
    about: About,
    /// The user went there or changed it, so a key may follow at once.
    pub by_user: bool,
    /// Since when it is there, if that wasn't the user.
    since: Option<u64>,
    /// When a key came too soon.
    early: Option<u64>,
}

impl Planner {
    fn about_now(&self) -> About {
        let i = self.chosen();
        let why = self.why();
        About {
            view: self.view,
            id: match why {
                Some((_, session)) => session.to_owned(),
                None => i.map_or_else(String::new, |i| i.id.clone()),
            },
            stage: i.map(|i| (i.stage, i.draft)),
            helps: self.view == View::Tree && self.helps(),
            why: why.map(|(w, _)| (w.id.clone(), w.at)),
            sure: self.sure.as_ref().map(|s| s.1),
        }
    }

    /// Takes in what the keys are about by now.
    pub(super) fn notice(&mut self) {
        let now = self.about_now();
        let by_user = std::mem::take(&mut self.seen.by_user);
        if now == self.seen.about {
            return;
        }
        if self.view == View::Inbox && now.why != self.seen.about.why {
            // Another one shows from its beginning.
            self.down = 0;
        }
        // A question has to be read, whoever brought it into view.
        let asks = self.why().is_some_and(|w| is_asked(w.0.kind));
        let at_once = by_user && !asks && now.sure.is_none();
        self.seen.since = (!at_once).then_some(self.now);
        self.seen.about = now;
    }

    /// Whether a key changes or answers what is chosen, or has agents begin.
    pub(super) fn acts(&self, k: KeyCode) -> bool {
        let KeyCode::Char(c) = k else { return false };
        matches!(c, 'x' | 'y' | 's' | 'd' | 'r' | 'R' | 'u' | 'p' | '1'..='9') && self.does(k)
    }

    /// Whether what a key is about has been there long enough for it to be meant.
    pub(super) fn is_meant(&mut self) -> bool {
        self.notice();
        let over = |at: Option<u64>, by: u64| at.is_none_or(|at| self.now >= at + by);
        let held = self.seen.since.is_some() && !over(self.seen.early, HELD);
        let meant = over(self.seen.since, SETTLED) && !held;
        self.seen.early = (!meant).then_some(self.now);
        meant
    }

    /// The chat doesn't show, and what it asks takes no answer before it does.
    pub(super) fn hide_question(&mut self) {
        if let Some(t) = &mut self.talk {
            t.screen.chat.shows_question(false);
        }
    }
}
