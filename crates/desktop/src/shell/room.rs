//! What a window has room for. In a narrow one the sessions and the panel lie over the
//! conversation, and only while they are wanted.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Window, div};

use super::Shell;
use super::panel::WIDE as PANEL;
use super::side::SIDE;
use crate::desk::{Action, Desk};

/// A window narrower than this has no room for the sessions beside the conversation.
const NARROW: f32 = 760.;
/// Less than this isn't left of the conversation beside the panel.
const LEAST: f32 = 420.;
/// And of a page with a diff.
const LEAST_PAGE: f32 = 860.;
/// What two panes need side by side.
const TWO: f32 = 700.;

/// What lies over the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Drawer {
    Sessions,
    Panel,
}

/// What stands beside the conversation in a window this wide, of what is wanted there: the
/// sessions, the panel, and how much is left.
pub(super) fn split(width: f32, sessions: bool, panel: bool, page: bool) -> (bool, bool, f32) {
    let sessions = sessions && width >= NARROW;
    let left = width - if sessions { SIDE } else { 0. };
    let panel = panel && left - PANEL >= if page { LEAST_PAGE } else { LEAST };
    (sessions, panel, left - if panel { PANEL } else { 0. })
}

fn width(window: &Window) -> f32 {
    f32::from(window.viewport_size().width)
}

impl Shell {
    pub(super) fn split(&self, window: &Window) -> (bool, bool, f32) {
        // What the panel holds is about the session in view, which those pages aren't.
        // Beside the words of an item there is no room for it.
        let of = |d: &Desk| {
            let todo = d.todo.shows.is_some() || d.item_in_view().is_some();
            d.panel && d.settings.is_none() && d.archive.is_none() && !todo
        };
        let (sessions, panel, page) = self
            .store
            .with_state(|d| (d.sidebar, of(d), d.page.is_some()));
        split(width(window), sessions, panel, page)
    }

    /// Whether the pane takes the place of the conversation, since both have no room.
    pub(super) fn alone(&self, window: &Window) -> bool {
        self.split(window).2 < TWO
    }

    /// Opens or closes what has no room beside the conversation. `false` where there is room, and
    /// it is for the store to keep.
    pub(super) fn takes_drawer(&mut self, a: &Action, window: &mut Window) -> bool {
        let w = width(window);
        let (sessions, page) = self.store.with_state(|d| (d.sidebar, d.page.is_some()));
        let it = match a {
            Action::Sidebar if w < NARROW => Drawer::Sessions,
            Action::Panel if !split(w, sessions, true, page).1 => Drawer::Panel,
            _ => return false,
        };
        self.drawer = (self.drawer != Some(it)).then_some(it);
        true
    }

    pub(super) fn close_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drawer = None;
        self.write_on(window, cx);
        cx.notify();
    }

    /// It is closed by going anywhere from it, and has no reason to be once there is room.
    pub(super) fn mind_drawer(&mut self, window: &Window) {
        let now = self.store.with_state(|d| {
            let over = d.archive.is_some() || d.todo.shows.is_some();
            (d.front, d.page.is_some(), over, d.sidebar)
        });
        let there = split(width(window), now.3, true, now.1);
        let fits = match self.drawer {
            Some(Drawer::Sessions) => width(window) >= NARROW,
            Some(Drawer::Panel) => there.1,
            None => false,
        };
        let now = (now.0, now.1, now.2);
        if fits || self.drawn_at != now {
            self.drawer = None;
        }
        self.drawn_at = now;
    }

    pub(super) fn drawer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        let it = self.drawer?;
        let inner = match it {
            Drawer::Sessions => self.sidebar(window, cx),
            Drawer::Panel => self.panel(window, cx),
        };
        Some(
            div()
                .id("drawer")
                .absolute()
                .inset_0()
                .flex()
                .when(it == Drawer::Panel, gpui::Styled::justify_end)
                .bg(gpui::black().opacity(if l.dark { 0.45 } else { 0.2 }))
                .occlude()
                .on_click(cx.listener(|this, _, window, cx| this.close_drawer(window, cx)))
                .child(
                    div()
                        .id("drawer-in")
                        .h_full()
                        .max_w_full()
                        .shadow_xl()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(inner),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_conversation_keeps_its_room() {
        let split = |w: f32, sessions: bool| split(w, sessions, true, false);
        assert_eq!(split(1280., true), (true, true, 1280. - SIDE - PANEL));
        assert_eq!(split(900., true), (true, false, 900. - SIDE));
        assert_eq!(split(900., false), (false, true, 900. - PANEL));
        assert_eq!(split(700., true), (false, true, 700. - PANEL));
        assert_eq!(split(520., true), (false, false, 520.));
        let page = |w: f32| super::split(w, true, true, true).1;
        assert!(!page(1280.) && page(1440.));
    }
}
