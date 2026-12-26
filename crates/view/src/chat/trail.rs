//! The way through the lists: Escape goes back to the one that a list was opened from, and closes it
//! where there was none.

use super::Chat;
use super::kinds::KindPick;
use crate::menu::{Item, Menu, Pick};

/// The lists that led to the one in view, the first of them first.
#[derive(Debug, Clone, Default)]
pub struct Trail {
    before: Vec<Menu>,
    /// The one that something was just picked in, for the list that this may open.
    picked: Option<Menu>,
    /// The title of the one in view, which is the same list when it is made anew.
    now: String,
}

impl Chat {
    /// To be told before something is picked. It goes back with [`Self::came_by`] afterwards.
    pub fn trail(&mut self) -> Trail {
        self.mind_trail();
        let chosen = self.menu.as_ref().and_then(Menu::chosen);
        if chosen.is_some_and(|i| i.pick == Pick::Models) {
            // The same list, asked for once more, comes in this one's place.
            let mut before = std::mem::take(&mut self.trail.before);
            return Trail {
                picked: before.pop(),
                before,
                now: String::new(),
            };
        }
        let leads = |m: &Menu| !m.typed && m.chosen().is_none_or(|i| !changes(&i.pick));
        Trail {
            picked: self.menu.clone().filter(leads),
            ..std::mem::take(&mut self.trail)
        }
    }

    /// What was picked is done, or is on its way.
    pub fn came_by(&mut self, trail: Trail) {
        if self.opens {
            // It led to another session, which has lists of its own.
            return self.leave_trail();
        }
        self.trail = trail;
        self.mind_trail();
    }

    /// Something else was done, so what opens now was opened by itself.
    pub(super) fn leave_trail(&mut self) {
        self.trail = Trail::default();
    }

    /// Closes the list, wherever it came from.
    pub fn close_menu(&mut self) {
        self.menu = None;
        self.leave_trail();
    }

    /// Sees to a list that is new in view.
    pub(super) fn mind_trail(&mut self) {
        let Some(m) = self.menu.as_mut().filter(|m| !m.typed && !m.minded) else {
            return;
        };
        m.minded = true;
        let w = &mut self.trail;
        let picked = w.picked.take();
        if let Some(at) = w.before.iter().position(|b| b.title == m.title) {
            w.before.truncate(at);
        } else if m.title != w.now {
            match picked {
                Some(p) => w.before.push(p),
                None => w.before.clear(),
            }
        }
        w.now.clone_from(&m.title);
        m.back = !w.before.is_empty();
    }

    /// Goes back to the list before, at the line that was chosen there, or closes the only one.
    /// `false` where none was in view.
    pub fn back_a_list(&mut self) -> bool {
        self.mind_trail();
        if self.menu.take().is_none() {
            return false;
        }
        let Some(was) = self.trail.before.pop() else {
            self.leave_trail();
            return true;
        };
        // What was changed since then shows in it.
        let has = |fits: &dyn Fn(&Pick) -> bool| was.items().iter().any(|i: &Item| fits(&i.pick));
        if has(&|p| matches!(p, Pick::Setting(_))) {
            self.offer_settings();
        } else if has(&|p| matches!(p, Pick::Kind(KindPick::One(_)))) && !has(&is_tool) {
            self.offer_kinds();
        } else if has(&|p| matches!(p, Pick::Kind(KindPick::All))) {
            let name = self.kind_at.clone();
            self.offer_kind(&name);
        } else {
            self.menu = Some(was.clone());
        }
        if let Some(m) = &mut self.menu {
            m.like(&was);
            m.minded = true;
            m.back = !self.trail.before.is_empty();
            self.trail.now.clone_from(&m.title);
        }
        true
    }
}

/// Whether it only changes something, so that what shows then is no step further.
const fn changes(p: &Pick) -> bool {
    matches!(
        p,
        Pick::Value { .. }
            | Pick::Kind(KindPick::Do(_) | KindPick::Tools { .. })
            | Pick::Forget(_)
            | Pick::ServerSwitch(..)
    )
}

fn is_tool(p: &Pick) -> bool {
    matches!(p, Pick::Kind(KindPick::Tools { .. }))
}
