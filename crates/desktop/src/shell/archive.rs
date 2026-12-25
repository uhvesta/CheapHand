//! The sessions that were put away.

use cheaphand_protocol::{AboutChange, Standing};
use cheaphand_text::plural;
use gpui::base::Input;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Window, div, px};

use super::side::ago;
use super::talk::WIDE;
use super::{Shell, icon};
use crate::desk::Action;

impl Shell {
    pub(super) fn archive(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let rows = store.with_state(|d| {
            d.archive.as_ref()?;
            let row = |(s, along): (&cheaphand_protocol::SessionEntry, usize)| {
                let mut about = Vec::new();
                let up = d.path_of(&s.id);
                if !up.is_empty() {
                    about.push(format!("in {}", up.join(" / ")));
                }
                if !s.host.is_empty() {
                    about.push(format!("on {}", s.host));
                }
                if along > 0 {
                    about.push(format!("with {} under it", plural(along, "session")));
                }
                (
                    s.id.clone(),
                    d.title_of(&s.id),
                    about.join(" · "),
                    ago(s.ago),
                )
            };
            Some(d.put_away().into_iter().map(row).collect::<Vec<_>>())
        })?;
        let empty = rows.is_empty();
        let rows = rows.into_iter().enumerate();
        let rows = rows.map(|(i, (id, title, about, when))| {
            div()
                .id(("away", i))
                .group("away")
                .min_h(px(48.))
                .px_3()
                .py(px(6.))
                .flex()
                .items_center()
                .gap_3()
                .rounded(px(8.))
                .hover(move |s| s.bg(l.raised))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(title))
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
                .child(
                    div()
                        .id(("back", i))
                        .h(px(26.))
                        .px_3()
                        .flex()
                        .flex_none()
                        .items_center()
                        .rounded(px(7.))
                        .border_1()
                        .border_color(l.line)
                        .bg(l.ground)
                        .text_size(px(12.5))
                        .invisible()
                        .group_hover("away", |s| s.visible())
                        .cursor_pointer()
                        .hover(move |s| s.bg(l.hover))
                        .on_click(self.sends(
                            move || Action::Change {
                                session: id.clone(),
                                change: AboutChange::Stand {
                                    standing: Standing::Open,
                                },
                            },
                            cx,
                        ))
                        .child("Unarchive"),
                )
                .child(
                    div()
                        .w(px(28.))
                        .flex_none()
                        .text_right()
                        .text_size(px(12.))
                        .text_color(l.faint)
                        .child(when),
                )
        });
        let rows: Vec<_> = rows.collect();
        Some(
            div()
                .id("archive")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .w_full()
                        .max_w(px(WIDE))
                        .p(px(24.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .h(px(36.))
                                .mb_3()
                                .px_3()
                                .flex()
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
                        .children(rows)
                        .when(empty, |e| {
                            e.child(
                                div()
                                    .px_3()
                                    .text_color(l.faint)
                                    .child("Nothing in the archive fits."),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}
