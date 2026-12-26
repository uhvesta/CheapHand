//! What a window has room for. In a narrow one the sessions and the panel lie over the
//! conversation, and only while they are wanted.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Window, div};

use super::Shell;
use super::aim::WIDE as INTENT;
use super::panel::WIDE as PANEL;
use super::side::SIDE;
use crate::desk::{Action, Desk};
use crate::look::unzoomed;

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
/// sessions, the panel with its width, and how much is left.
pub(super) fn split(
    width: f32,
    sessions: bool,
    panel: Option<f32>,
    page: bool,
) -> (bool, bool, f32) {
    let sessions = sessions && width >= NARROW;
    let left = width - if sessions { SIDE } else { 0. };
    let least = if page { LEAST_PAGE } else { LEAST };
    let panel = panel.filter(|wide| left - wide >= least);
    (sessions, panel.is_some(), left - panel.unwrap_or(0.))
}

/// How wide the panel is that goes with the session in view.
fn wide(d: &Desk) -> f32 {
    if d.intent_in_view().is_some() {
        INTENT
    } else {
        PANEL
    }
}

fn width(window: &Window) -> f32 {
    unzoomed(window.viewport_size().width)
}

impl Shell {
    pub(super) fn split(&self, window: &Window) -> (bool, bool, f32) {
        // What the panel holds is about the session in view, which those pages aren't.
        let of = |d: &Desk| {
            let own = !d.plan.inbox && d.settings.is_none() && d.archive.is_none();
            let there = if d.intent_in_view().is_some() {
                // A chat beside this one needs the room more.
                !d.plan.shut && d.in_view().beside.is_none()
            } else {
                d.panel
            };
            (own && there).then(|| wide(d))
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
        let (sessions, panel, page) = self
            .store
            .with_state(|d| (d.sidebar, wide(d), d.page.is_some()));
        let it = match a {
            Action::Sidebar if w < NARROW => Drawer::Sessions,
            Action::Panel if !split(w, sessions, Some(panel), page).1 => Drawer::Panel,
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
            let over = d.archive.as_ref().map(|_| false);
            let over = over.or(d.plan.inbox.then_some(true));
            (d.front, d.page.is_some(), over, d.sidebar, wide(d))
        });
        let there = split(width(window), now.3, Some(now.4), now.1);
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
        let split = |w: f32, sessions: bool| split(w, sessions, Some(PANEL), false);
        assert_eq!(split(1280., true), (true, true, 1280. - SIDE - PANEL));
        assert_eq!(split(900., true), (true, false, 900. - SIDE));
        assert_eq!(split(900., false), (false, true, 900. - PANEL));
        assert_eq!(split(700., true), (false, true, 700. - PANEL));
        assert_eq!(split(520., true), (false, false, 520.));
        let page = |w: f32| super::split(w, true, Some(PANEL), true).1;
        assert!(!page(1280.) && page(1440.));
    }
}
