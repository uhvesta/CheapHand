//! The conversation.

use std::collections::HashMap;

use cheaphand_view::{Body, Chat, Shown};
use gpui::base::Scrollbar;
use gpui::base::text::TextViewState;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, FollowMode, FontWeight, ListAlignment, ListOffset, ListState,
    Window, div, list, px,
};

use super::side::trouble;
use super::{Shell, icon};

/// How wide the text gets, with the room beside it.
pub(super) const WIDE: f32 = 780.;
/// How many entries keep their laid out text when they are out of view.
const KEPT: usize = 160;

/// Formatted text, kept until its entry changes.
pub(super) struct Kept {
    pub rev: u64,
    pub state: Entity<TextViewState>,
    /// When it was last drawn, counted in drawings.
    used: u64,
}

/// What the window keeps for one session.
pub(super) struct Pane {
    pub list: ListState,
    /// The key and the revision of each entry that the list knows, how much of it shows, and how
    /// many others share its line, with 0 for one that is on another's.
    known: Vec<(u64, u64, Shown, usize)>,
    pub texts: HashMap<u64, Kept>,
    drawn: u64,
    /// The entry that was looked for last.
    pub sought: Option<u64>,
    /// The one with the line over it that says what is new.
    news: Option<u64>,
}

impl Default for Pane {
    fn default() -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            list,
            known: Vec::new(),
            texts: HashMap::new(),
            drawn: 0,
            sought: None,
            news: None,
        }
    }
}

impl Pane {
    /// Tells the list what is new, gone or changed.
    pub fn keep_step(&mut self, c: &Chat) {
        let mut now = Vec::with_capacity(c.entries.len());
        while let Some(e) = c.entries.get(now.len()) {
            let at = now.len();
            let n = c.sharing(at, false);
            now.push((e.key, e.rev, c.shown(at, false), n));
            let others = c.entries[at + 1..at + n].iter();
            now.extend(others.map(|e| (e.key, e.rev, Shown::Line, 0)));
        }
        let same = self
            .known
            .iter()
            .zip(&now)
            .take_while(|(a, b)| a.0 == b.0)
            .count();
        let count = c.entries.len();
        if same < self.known.len() || same < count {
            self.list.splice(same..self.known.len(), count - same);
            if same == 0 {
                self.texts.clear();
                self.list.set_follow_mode(FollowMode::Tail);
            }
        }
        for (i, (was, is)) in self.known.iter().zip(&now).take(same).enumerate() {
            if was != is {
                self.list.remeasure_items(i..i + 1);
            }
        }
        self.known = now;
    }

    /// The line over what is new came, or went, which changes how high its entry is.
    pub fn mind_news(&mut self, c: &Chat) {
        let now = c.news();
        if self.news != now {
            for key in [self.news, now].into_iter().flatten() {
                if let Some(at) = c.entries.iter().position(|e| e.key == key) {
                    self.list.remeasure_items(at..at + 1);
                }
            }
            self.news = now;
        }
    }

    /// Brings what was found, or is to be shown, into view.
    pub fn show_place(&mut self, c: &Chat) {
        let at = c.found.map(|f| f.entry).or(c.reveal);
        let Some(at) = at.filter(|at| *at < c.entries.len()) else {
            return;
        };
        self.sought = c.found.map(|f| c.entries[f.entry].key);
        let news = c.news() == Some(c.entries[at].key);
        self.list.scroll_to(ListOffset {
            item_ix: at,
            offset_in_item: px(if news { -8. } else { -40. }),
        });
    }

    /// The formatted text of the entry `key`, made or changed if it has to be.
    pub fn text(
        &mut self,
        key: u64,
        rev: u64,
        text: &str,
        cx: &mut Context<Shell>,
    ) -> Entity<TextViewState> {
        self.drawn += 1;
        let used = self.drawn;
        if let Some(k) = self.texts.get_mut(&key) {
            k.used = used;
            if k.rev != rev {
                k.rev = rev;
                k.state.update(cx, |s, cx| s.set_text(text, cx));
            }
            return k.state.clone();
        }
        if self.texts.len() >= KEPT {
            // Half of them go at once, so that this is seldom.
            let mut old: Vec<_> = self.texts.iter().map(|(k, t)| (t.used, *k)).collect();
            old.sort_unstable();
            for (_, k) in old.iter().take(KEPT / 2) {
                self.texts.remove(k);
            }
        }
        let state = cx.new(|cx| TextViewState::markdown(text, cx).selectable(true));
        let kept = Kept {
            rev,
            state: state.clone(),
            used,
        };
        self.texts.insert(key, kept);
        state
    }
}

impl Shell {
    pub(super) fn talk(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let store = self.store.clone();
        let (front, place, bare, wrong) = store.with_state(|d| {
            let c = &d.in_view().chat;
            let bare = c.entries.iter().all(|e| matches!(e.body, Body::Hello));
            // A folder of cheaphand's own is nobody's to see.
            let own = c.cwd.contains("/.cheaphand/spaces/");
            let place = if own { String::new() } else { c.place() };
            (d.front, place, bare, trouble(&d.linked, &l))
        });
        let pane = self.panes.entry(front).or_default();
        let state = pane.list.clone();
        let following = state.is_following_tail();
        self.mind_end(&state, window, cx);
        let entries = list(state.clone(), cx.processor(Self::entry)).size_full();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(wrong.map(|(why, color)| {
                div()
                    .mx_4()
                    .my_2()
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(8.))
                    .bg(l.removed)
                    .text_size(px(13.))
                    .child(icon("warning", 16.).text_color(color))
                    .child(div().flex_1().min_w_0().child(why))
            }))
            .children(self.over(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(entries)
                    .child(Scrollbar::vertical(&state).id("talk-bar"))
                    .when(bare, |e| e.child(self.hello(&place)))
                    .when(!following && !bare, |e| {
                        e.child(self.to_the_end(cx, state.clone()))
                    }),
            )
            .child(self.below(window, cx))
            .into_any_element()
    }

    /// What an empty session shows.
    fn hello(&self, place: &str) -> impl IntoElement + use<> {
        let l = self.look;
        let hint = |keys: &'static str, about: &'static str| {
            div()
                .flex()
                .gap_3()
                .child(
                    div()
                        .w(px(20.))
                        .flex_none()
                        .text_color(l.accent)
                        .font_family(crate::look::MONO)
                        .child(keys),
                )
                .child(about)
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(22.))
                    .line_height(px(30.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("What should we work on?"),
            )
            .when(!place.is_empty(), |e| {
                e.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_color(l.quiet)
                        .child(icon("folder", 15.).text_color(l.faint))
                        .child(place.to_owned()),
                )
            })
            .child(
                div()
                    .mt_4()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(13.))
                    .text_color(l.faint)
                    .child(hint("/", "for commands"))
                    .child(hint("@", "to name a file"))
                    .child(hint("!", "to run a command yourself")),
            )
    }

    /// Goes to the end of the conversation, and stays there.
    fn to_the_end(&self, cx: &Context<Self>, state: ListState) -> impl IntoElement + use<> {
        let l = self.look;
        div()
            .absolute()
            .bottom(px(10.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("to-the-end")
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(l.raised)
                    .border_1()
                    .border_color(l.line)
                    .shadow_md()
                    .cursor_pointer()
                    .hover(move |s| s.bg(l.hover))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        state.set_follow_mode(FollowMode::Tail);
                        cx.notify();
                    }))
                    .child(icon("chevron-down", 16.).text_color(l.quiet)),
            )
    }
}
