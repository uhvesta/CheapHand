//! The pane where the agent's writing shows as it goes.

use crate::look::px;
use gpui::prelude::*;
use gpui::{AnyElement, Context, ScrollStrategy, div};

use super::reach::Reach as _;
use super::{Shell, icon};
use crate::desk::{Action, Desk};
use crate::editor::Doc;
use crate::pair::Pairing;

fn doc(d: &Desk) -> Option<&Doc> {
    d.pair.doc()
}

impl Shell {
    /// Has the place that the agent is at in view, with a few lines after it.
    pub(super) fn go_along(&mut self, d: &Desk) {
        if self.pair_moved == d.pair.moved {
            return;
        }
        self.pair_moved = d.pair.moved;
        if let Some(doc) = d.pair.doc()
            && let Some(at) = doc.place()
        {
            let to = (at + 3).min(doc.len().saturating_sub(1));
            self.code_list.scroll_to_item(to, ScrollStrategy::Center);
        }
    }

    pub(super) fn pair(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        store.with_state(|d| {
            let p = &d.pair;
            if !p.open {
                return None;
            }
            let tabs = p.docs.iter().enumerate().map(|(i, doc)| {
                let on = i == p.at;
                let name = crate::tree::name_of(&doc.path).to_owned();
                div()
                    .id(("file", i))
                    .h(px(26.))
                    .px(px(9.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_color(if on { l.text } else { l.faint })
                    .when(on, |e| e.bg(l.field))
                    .when(!on, |e| e.hover(move |s| s.bg(l.hover)))
                    .on_click(self.sends(move || Action::Pair(Pairing::Front(i)), cx))
                    .reach(&l)
                    .child(name)
                    // As long as something in it isn't saved.
                    .when(doc.pending(), |e| {
                        e.child(div().size(px(6.)).rounded_full().bg(l.accent))
                    })
            });
            let follow = p.follow;
            let word = if follow { "Following" } else { "Follow" };
            let follows = div()
                .id("follow")
                .h(px(24.))
                .px_2()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .text_size(px(12.))
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .on_click(self.sends(move || Action::Pair(Pairing::Follow(!follow)), cx))
                .reach(&l)
                .text_color(if follow { l.faint } else { l.accent })
                .when(!follow, |e| {
                    e.border_1().border_color(l.accent.opacity(0.5))
                })
                .child(word);
            let head = div()
                .h(px(38.))
                .pl_2()
                .pr(px(6.))
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .border_b_1()
                .border_color(l.line)
                .text_size(px(12.5))
                .child(
                    div()
                        .id("files")
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .overflow_x_scroll()
                        .children(tabs),
                )
                .child(follows)
                .child(
                    div()
                        .id("close-pair")
                        .size(px(24.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(l.hover))
                        .on_click(self.sends(|| Action::Pair(Pairing::Toggle), cx))
                        .reach(&l)
                        .child(icon("x", 13.).text_color(l.faint)),
                );
            let body = p.doc().map_or_else(
                || {
                    div()
                        .flex_1()
                        .p_4()
                        .text_size(px(13.))
                        .text_color(l.faint)
                        .child("What the agent writes shows here.")
                        .into_any_element()
                },
                |it| self.code("pair-code", it, doc, &self.code_list, cx),
            );
            // Where it is and whether that is in the file yet, once, at the bottom.
            let foot = p.doc().map(|doc| {
                div()
                    .h(px(28.))
                    .px_3()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_3()
                    .border_t_1()
                    .border_color(l.line)
                    .text_size(px(12.))
                    .text_color(l.faint)
                    .child(div().flex_1().min_w_0().truncate().child(doc.path.clone()))
                    .when(doc.pending(), |e| {
                        e.child(div().flex_none().text_color(l.accent).child(
                            if doc.caret().is_some() {
                                "Writing, not saved yet"
                            } else {
                                "Not saved yet"
                            },
                        ))
                    })
            });
            Some(
                div()
                    .id("pair")
                    .h_full()
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .border_l_1()
                    .border_color(l.line)
                    // Whoever scrolls wants to look at something else.
                    .on_scroll(cx.listener(|this, _, window, cx| {
                        if this.store.with_state(|d| d.pair.follow) {
                            this.send(Action::Pair(Pairing::Follow(false)), window, cx);
                        }
                    }))
                    .child(head)
                    .child(body)
                    .children(foot)
                    .into_any_element(),
            )
        })
    }
}
