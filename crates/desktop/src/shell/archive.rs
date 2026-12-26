//! The sessions that were put away.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use crate::look::px;
use cheaphand_text::plural;
use gpui::base::{Input, Scrollbar};
use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, Context, Window, div, uniform_list};

use super::reach::Reach as _;
use super::talk::WIDE;
use super::{Shell, icon};
use crate::carry::Carrying;
use crate::desk::{Action, Desk};
use crate::tree::{ago, parents};

/// How high a line is, with what it says under its title.
const ROW: f32 = 53.;

impl Shell {
    pub(super) fn archive(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let (all, unsought) = self.store.with_state(|d| {
            let sought = d.archive.as_ref()?;
            let all = d.put_away().into_iter();
            let all: Rc<Vec<_>> = Rc::new(all.map(|(s, along)| (s.id.clone(), along)).collect());
            Some((all, sought.trim().is_empty()))
        })?;
        let empty = all.is_empty();
        // There may be thousands, so only those in view are drawn.
        let rows = uniform_list(
            "archived",
            all.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let store = this.store.clone();
                store.with_state(|d| {
                    let up = parents(&d.sessions);
                    let row = |i: usize| this.away_line(d, &up, i, &all[i], cx);
                    range.map(row).collect::<Vec<_>>()
                })
            }),
        )
        .track_scroll(&self.away_list)
        .size_full();
        let bar = Scrollbar::vertical(&self.away_list).id("archived-bar");
        Some(
            div()
                .id("archive")
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .size_full()
                        .max_w(px(WIDE))
                        .px(px(24.))
                        .pt(px(24.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(px(36.))
                                .mb_3()
                                .px_3()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap_2()
                                .rounded(px(9.))
                                .bg(l.field)
                                .child(icon("search", 15.).text_color(l.faint))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&self.seek_archive)),
                                ),
                        )
                        .when(!empty, |e| e.child(div().flex_1().min_h_0().child(rows)))
                        .when(empty, |e| {
                            e.child(
                                div()
                                    .px_3()
                                    .text_color(l.faint)
                                    .child(if unsought {
                                        "Nothing is archived. A session gets here with /archive, or by the right mouse button in the list."
                                    } else {
                                        "Nothing in the archive fits."
                                    }),
                            )
                        }),
                )
                .child(bar)
                .into_any_element(),
        )
    }

    /// One of them, with how many went along with it.
    fn away_line(
        &self,
        d: &Desk,
        up: &HashMap<&str, &str>,
        at: usize,
        (id, along): &(String, usize),
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let Some(s) = d.entry_of(id) else {
            return div().h(px(ROW)).into_any_element();
        };
        let mut about = Vec::new();
        let up = d.path_in(up, id);
        if !up.is_empty() {
            about.push(format!("in {}", up.join(" / ")));
        }
        if !s.host.is_empty() {
            about.push(format!("on {}", crate::machines::short(&s.host)));
        }
        let went = s.about.went.as_ref();
        if let Some(w) = went {
            let to = if w.to.is_empty() {
                "another machine".to_owned()
            } else {
                crate::machines::short(&w.to)
            };
            about.push(format!("moved to {to}"));
        }
        if *along > 0 {
            about.push(format!("with {} under it", plural(*along, "session")));
        }
        let about = about.join(" · ");
        let go = match went {
            Some(_) => Action::Carry(Carrying::Gone(id.clone())),
            None => Action::Go {
                session: id.clone(),
                cwd: s.cwd.clone(),
            },
        };
        let id = id.clone();
        div()
            .id(("away", at))
            .group("away")
            .h(px(ROW))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded(px(8.))
            .cursor_pointer()
            .hover(move |s| s.bg(l.raised))
            // It can be read, and stays where it is until it is brought back.
            .on_click(self.sends(move || go.clone(), cx))
            .reach(&l)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(d.title_of(&s.id)))
                    .when(!about.is_empty(), |e| {
                        e.child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(l.faint)
                                .child(about),
                        )
                    }),
            )
            // One that went is gone to, or taken up again on purpose.
            .children(went.is_none().then(|| {
                div()
                    .id(("back", at))
                    .h(px(26.))
                    .px_3()
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(l.line)
                    .text_size(px(12.5))
                    .text_color(l.quiet)
                    .cursor_pointer()
                    .hover(move |s| s.bg(l.hover).text_color(l.text))
                    .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        // The next one has come to where it was.
                        if e.click_count() < 2 {
                            let session = id.clone();
                            this.send(Action::Away { session, on: false }, window, cx);
                        }
                    }))
                    .reach(&l)
                    .child("Unarchive")
            }))
            .child(
                div()
                    .w(px(28.))
                    .flex_none()
                    .text_right()
                    .text_size(px(12.))
                    .text_color(l.faint)
                    .child(ago(s.ago)),
            )
            .into_any_element()
    }
}
