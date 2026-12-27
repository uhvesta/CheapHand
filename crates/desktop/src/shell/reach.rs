//! Where the keys go: what Tab stops at, from block to block, and what Escape leaves.

use gpui::prelude::*;
use gpui::{Context, Div, FocusHandle, Focusable, Hsla, Stateful, Window};

use super::Shell;
use crate::desk::{Action, Desk, Do};
use crate::intents::Deed;
use crate::look::{Look, ring};

/// Something to press that Tab reaches as well. Enter or Space press it then.
pub(super) trait Reach: Sized {
    fn reach(self, l: &Look) -> Self {
        self.reach_on(l.accent)
    }

    /// The same with a ring of a color that shows on what it is drawn on.
    fn reach_on(self, ring: Hsla) -> Self;
}

impl Reach for Stateful<Div> {
    fn reach_on(self, color: Hsla) -> Self {
        self.tab_index(0)
            .focus_visible(move |s| s.shadow(ring(color)))
    }
}

/// Where the keys are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum At {
    Message,
    /// A box that finds something, and whether there is something in it.
    Sessions(bool),
    Archive(bool),
    Options(bool),
    /// The boxes of the pane beside the conversation.
    Beside,
    /// The box with an intent, and that with an answer in the inbox.
    Intent,
    /// A block, a button or the tree.
    Thing,
    Nowhere,
}

/// What there is to leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Open {
    pub at: At,
    pub ssh: bool,
    pub palette: bool,
    pub drawer: bool,
    pub menu: bool,
    /// A setting that is being written, and the page with all of them.
    pub setting: bool,
    pub settings: bool,
    pub archive: bool,
    /// The inbox.
    pub sheet: bool,
    pub page: bool,
}

/// What Escape does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Leave {
    Ssh,
    Palette,
    Drawer,
    /// The words in the box that the keys are in.
    Words,
    Menu,
    Setting,
    Settings,
    Archive,
    Sheet,
    Page,
    Beside,
    /// The keys go back to the message box, and that is all.
    Place,
    /// Nothing is nearer than the conversation: its turn stops, or its message box is emptied.
    Turn,
}

/// The nearest thing that is open, from the top down.
pub(super) const fn nearest(o: Open) -> Leave {
    match o {
        Open { ssh: true, .. } => Leave::Ssh,
        Open { palette: true, .. } => Leave::Palette,
        Open {
            at: At::Sessions(true) | At::Archive(true) | At::Options(true),
            ..
        } => Leave::Words,
        Open { menu: true, .. } => Leave::Menu,
        Open { setting: true, .. } => Leave::Setting,
        Open { drawer: true, .. } => Leave::Drawer,
        Open {
            at: At::Sessions(false) | At::Intent,
            ..
        } => Leave::Place,
        Open { settings: true, .. } => Leave::Settings,
        Open { archive: true, .. } => Leave::Archive,
        Open { sheet: true, .. } => Leave::Sheet,
        Open { page: true, .. } => Leave::Page,
        Open { at: At::Beside, .. } => Leave::Beside,
        Open { at: At::Thing, .. } => Leave::Place,
        _ => Leave::Turn,
    }
}

impl Shell {
    /// What has the keys, for a test.
    #[doc(hidden)]
    pub fn keys_at(&self, window: &Window, cx: &Context<Self>) -> String {
        if self.ask.read(cx).focus_handle(cx).is_focused(window) {
            return "Palette".to_owned();
        }
        if self.tree.is_focused(window) {
            return "Tree".to_owned();
        }
        match self.block(window) {
            Some((_, key)) => format!("Block {key}"),
            None => format!("{:?}", self.at(window, cx)),
        }
    }

    /// How far down the block of an entry begins, for a test.
    #[doc(hidden)]
    pub fn top_of(&self, key: u64) -> Option<f32> {
        let front = self.store.with_state(|d| d.front);
        self.panes.get(&front)?.top_of(key).map(f32::from)
    }

    /// Whether the end of the conversation is kept in view, for a test.
    #[doc(hidden)]
    pub fn follows(&self) -> bool {
        let front = self.store.with_state(|d| d.front);
        let p = self.panes.get(&front);
        p.is_some_and(|p| p.list.is_following_tail())
    }

    /// Whether something stands beside the conversation, and what lies over it, for a test.
    #[doc(hidden)]
    pub fn stands(&self) -> (bool, String) {
        let beside = self.store.with_state(|d| d.in_view().beside.is_some());
        let over = self.drawer.map(|d| format!("{d:?}"));
        (beside, over.unwrap_or_default())
    }

    /// Whether it says what a second Escape would do, for a test.
    #[doc(hidden)]
    pub fn hints(&self) -> bool {
        self.store
            .with_state(|d| d.in_view().chat.flashed().is_some() && d.in_view().chat.hints())
    }

    pub(super) fn at(&self, window: &Window, cx: &Context<Self>) -> At {
        let on = |f: FocusHandle| f.is_focused(window);
        let words = |i: &gpui::Entity<gpui::base::input::InputState>| {
            let i = i.read(cx);
            on(i.focus_handle(cx)).then(|| !i.value().is_empty())
        };
        if on(self.message.read(cx).focus_handle(cx)) {
            return At::Message;
        }
        if let Some(some) = words(&self.search) {
            return At::Sessions(some);
        }
        if let Some(some) = words(&self.seek_archive) {
            return At::Archive(some);
        }
        if let Some(some) = words(&self.seek_settings) {
            return At::Options(some);
        }
        let boxes = [&self.words, &self.intent];
        if boxes.iter().any(|b| on(b.read(cx).focus_handle(cx))) {
            return At::Beside;
        }
        if self.plan.has_keys(window, cx) {
            return At::Intent;
        }
        match window.focused(cx) {
            Some(f) if f != self.focus => At::Thing,
            // Escape takes that back, and stops nothing yet.
            _ if self.has_marked(window) => At::Thing,
            _ => At::Nowhere,
        }
    }

    /// Something else than a second Escape came.
    pub(super) fn calm(&self) {
        if self.store.with_state(|d| d.in_view().chat.hints()) {
            self.store.send(Action::Do(Do::Calm));
        }
    }

    pub(super) fn on_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (menu, archive, page) = self.store.with_state(|d| {
            (
                d.picking().menu.is_some(),
                d.archive.is_some(),
                d.page.is_some(),
            )
        });
        let (settings, writes, kind) = self.store.with_state(|d| {
            let s = d.settings.as_ref();
            let writes = s.is_some_and(|s| s.writes.is_some());
            (s.is_some(), writes, s.is_some_and(|s| s.kind.is_some()))
        });
        let setting = writes || kind;
        let at = self.at(window, cx);
        let open = Open {
            at,
            ssh: self.ssh_asks != 0,
            palette: self.asked.is_some(),
            drawer: self.drawer.is_some(),
            menu,
            setting,
            settings,
            archive,
            sheet: self.store.with_state(|d| d.plan.inbox),
            page,
        };
        let leave = nearest(open);
        // The mode of the message box is nearer than anything else.
        let shell = |d: &Desk| {
            let t = d.in_view();
            let beside = t.beside.as_ref().is_some_and(|b| b.chat.shell().is_some());
            (t.chat.shell().is_some(), beside)
        };
        let (shell, beside) = self.store.with_state(shell);
        if leave == Leave::Beside && at == At::Beside && beside {
            return self.send(Action::DoBeside(Do::Escape), window, cx);
        }
        if leave == Leave::Turn && at == At::Message && shell {
            return self.act(Do::Escape, window, cx);
        }
        // What was opened in the conversation is nearer than all that Escape does to it.
        let near = match leave {
            Leave::Turn => true,
            Leave::Place => at == At::Thing && !self.has_marked(window),
            Leave::Beside => true,
            _ => false,
        };
        if near {
            let second = self
                .store
                .with_state(|d| d.in_view().beside.as_ref().map(|b| b.id));
            let there = match self.block(window) {
                Some((pane, _)) => second == Some(pane),
                None => at == At::Beside,
            };
            if self.close_opened(there, window, cx) {
                return;
            }
        }
        match leave {
            Leave::Page if self.unmark_review(cx) => {}
            Leave::Ssh => self.answer_ssh(false, window, cx),
            Leave::Palette => self.send(Action::LeavePalette, window, cx),
            Leave::Drawer => self.close_drawer(window, cx),
            Leave::Words => {
                let words = match at {
                    At::Sessions(_) => &self.search,
                    At::Options(_) => &self.seek_settings,
                    _ => &self.seek_archive,
                };
                words
                    .clone()
                    .update(cx, |s, cx| s.set_value("", window, cx));
                let a = match at {
                    At::Sessions(_) => Action::Search(String::new()),
                    At::Options(_) => Action::SeekSettings(String::new()),
                    _ => Action::SeekArchive(String::new()),
                };
                self.send(a, window, cx);
            }
            Leave::Setting | Leave::Settings => {
                let it = if writes {
                    Action::WriteSetting(None)
                } else if kind {
                    Action::Kind(None)
                } else {
                    Action::Settings
                };
                self.send(it, window, cx);
                self.write_on(window, cx);
            }
            Leave::Archive => {
                self.write_on(window, cx);
                self.send(Action::Archive, window, cx);
            }
            Leave::Place if at == At::Intent && !self.plan.instructs.is_empty() => {
                self.keep_prompt(window, cx);
            }
            Leave::Place
                if at == At::Intent && self.store.with_state(|d| !d.plan.edits.is_empty()) =>
            {
                self.deed(Deed::Edit(false), window, cx);
            }
            Leave::Sheet => {
                // An entry that shows in place of the list goes back to it first.
                let list = self.alone(window) && self.store.with_state(|d| d.plan.picked);
                let it = if list { Deed::Entry(None) } else { Deed::Leave };
                self.deed(it, window, cx);
            }
            Leave::Page => {
                self.write_on(window, cx);
                if !self.close_peek(cx) {
                    self.send(Action::ClosePage, window, cx);
                }
            }
            Leave::Beside => {
                let opened = |d: &Desk| {
                    let b = d.in_view().beside.as_ref();
                    b.is_some_and(|b| b.chat.opened_paste().is_some())
                };
                if self.store.with_state(opened) {
                    self.send(Action::DoBeside(Do::ClosePaste), window, cx);
                } else {
                    self.leave_beside(window, cx);
                }
            }
            Leave::Place => {
                self.marks.clear();
                self.write_on(window, cx);
            }
            Leave::Menu | Leave::Turn => {
                // Whose list it is gets the keys back once that is gone.
                let lists = |d: &Desk| d.picking().menu.as_ref().is_some_and(|m| !m.typed);
                if !self.writes_beside(window, cx) && !self.store.with_state(lists) {
                    self.write_on(window, cx);
                }
                let it = if settings { Do::CloseMenu } else { Do::Escape };
                self.act(it, window, cx);
            }
        }
    }

    /// Goes up from the pane beside the conversation, or closes it.
    pub(super) fn leave_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Action::Back, window, cx);
        if self.store.with_state(|d| d.in_view().beside.is_none()) {
            self.write_on(window, cx);
        }
    }

    // ------------------------------------------------------------ from one to the next

    /// Goes on to the next thing that can be pressed or written in. From a message box that is to
    /// the blocks over it first, and once it was come to like that, on to what follows it.
    pub(super) fn on_tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.block(window)
            && self.next_block(b, back, window, cx)
        {
            return;
        }
        let writes = matches!(self.at(window, cx), At::Message | At::Beside);
        let up = back || (writes && !self.by_tab);
        if up {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        self.by_tab = true;
        self.on_setting(window);
        if self.tree.is_focused(window) {
            self.tree_at_front(cx);
        } else if let Some((pane, key)) = self.block(window)
            && let Some(p) = self.panes.get(&pane)
        {
            p.reveal(key);
        }
        cx.notify();
    }

    /// Up and Down go from block to block too, while the keys are at one.
    pub(super) fn step_block(
        &mut self,
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(b) = self.block(window) else {
            return false;
        };
        if !self.next_block(b, back, window, cx) && !back {
            self.leave_block(b.0, window, cx);
        }
        true
    }

    /// What had the keys isn't drawn any more: a block that was scrolled out of view, or a button
    /// that went once it was pressed. Until something else has them no key would do anything.
    pub(super) fn on_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((pane, _)) = self.block(window) {
            self.leave_block(pane, window, cx);
        } else if self
            .store
            .with_state(|d| d.page.is_none() && d.archive.is_none())
        {
            self.write_on(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
    }

    /// Keys that go to a box that isn't drawn would do nothing at all, not even bring it back. The
    /// window has them until it is there again.
    pub(super) fn mind_message(
        &mut self,
        hidden: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hidden = hidden;
        let message = self.message.read(cx).focus_handle(cx);
        if hidden && message.is_focused(window) {
            self.to_message = true;
            cx.defer_in(window, |this, window, cx| this.to_settings(window, cx));
        } else if !hidden && std::mem::take(&mut self.to_message) && self.focus.is_focused(window) {
            cx.defer_in(window, move |_, window, cx| message.focus(window, cx));
        }
    }

    /// The keys go to the box under the conversation that has the block.
    fn leave_block(&mut self, pane: u64, window: &mut Window, cx: &mut Context<Self>) {
        let beside = |d: &Desk| d.in_view().beside.as_ref().is_some_and(|b| b.id == pane);
        if self.store.with_state(beside) {
            self.words.read(cx).focus_handle(cx).focus(window, cx);
        } else {
            self.write_on(window, cx);
        }
    }

    /// The pane and the entry that the keys are at.
    pub(super) fn block(&self, window: &Window) -> Option<(u64, u64)> {
        let mut all = self.panes.iter();
        all.find_map(|(id, p)| {
            let mut blocks = p.blocks.iter();
            let on = blocks.find(|(_, b)| b.1.is_focused(window))?;
            Some((*id, *on.0))
        })
    }

    fn next_block(
        &mut self,
        (pane, key): (u64, u64),
        back: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = self.panes.get_mut(&pane) else {
            return false;
        };
        let Some(next) = p.block_after(key, back) else {
            return false;
        };
        p.handle(next, window, cx).focus(window, cx);
        p.reveal(next);
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_leaves_the_nearest_first() {
        let all = Open {
            at: At::Sessions(true),
            ssh: true,
            palette: true,
            drawer: true,
            menu: true,
            setting: true,
            settings: true,
            archive: true,
            sheet: true,
            page: true,
        };
        // Each time what was left is gone.
        let mut o = all;
        let mut left = Vec::new();
        loop {
            let l = nearest(o);
            left.push(l);
            match l {
                Leave::Ssh => o.ssh = false,
                Leave::Palette => o.palette = false,
                Leave::Words => o.at = At::Sessions(false),
                Leave::Menu => o.menu = false,
                Leave::Setting => o.setting = false,
                Leave::Settings => o.settings = false,
                Leave::Drawer => o.drawer = false,
                Leave::Place => o.at = At::Message,
                Leave::Archive => o.archive = false,
                Leave::Sheet => o.sheet = false,
                Leave::Page => (o.page, o.at) = (false, At::Beside),
                Leave::Beside => o.at = At::Message,
                Leave::Turn => break,
            }
        }
        use Leave::*;
        let want = [
            Ssh, Palette, Words, Menu, Setting, Drawer, Place, Settings, Archive, Sheet, Page,
            Beside, Turn,
        ];
        assert_eq!(left, want);
        let bare = Open {
            at: At::Thing,
            ssh: false,
            palette: false,
            drawer: false,
            menu: false,
            setting: false,
            settings: false,
            archive: false,
            sheet: false,
            page: false,
        };
        assert_eq!(nearest(bare), Place);
        // On a page there is no message box to go back to.
        assert_eq!(nearest(Open { page: true, ..bare }), Page);
        assert_eq!(
            nearest(Open {
                at: At::Nowhere,
                ..bare
            }),
            Turn
        );
    }
}
