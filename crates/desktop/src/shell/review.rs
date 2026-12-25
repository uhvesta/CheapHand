//! The page with a diff, in place of the conversation: its head. What is under it is
//! review-base's.

use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, Window, div, px};

use super::panel::{label, plus_minus};
use super::reach::Reach as _;
use super::{Shell, icon};
use crate::aside::{PageOf, Reading};
use crate::desk::Action;

impl Shell {
    pub(super) fn review(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let narrow = self.alone(window);
        self.mind_files(narrow, cx);
        let page = store.with_state(|d| {
            let p = d.page.as_ref()?;
            let (counts, state) = match &p.state {
                Reading::There(_) if self.parts.is_none() => {
                    (None, Err("Nothing is changed.".to_owned()))
                }
                Reading::There(c) => (Some((c.add(), c.del())), Ok(c.files.len())),
                Reading::Waits => (None, Err("Reading the diff…".to_owned())),
                Reading::Failed(why) => (None, Err(why.clone())),
            };
            Some((
                p.title.clone(),
                p.about.clone(),
                p.label,
                p.url.clone(),
                p.of.clone(),
                counts,
                state,
            ))
        });
        let (title, about, word, url, of, counts, state) = page?;
        let ground = match of {
            PageOf::Pull(_) => gpui::rgb(0x001f_8b3d).into(),
            _ => gpui::rgb(0x000a_63ce).into(),
        };
        let unsent = self.store.with_state(|d| {
            let t = d.in_view();
            let n = t.unsent();
            (n > 0).then(|| (n, t.unsent_why.clone()))
        });
        let posts = unsent.is_some() && self.store.with_state(|d| d.in_view().chat.pull.is_some());
        let button = |id: &'static str, text: &'static str| {
            div()
                .id(id)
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
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .reach(&l)
                .child(text)
        };
        let again = self.store.with_state(|d| {
            let PageOf::Pull(id) = &d.page.as_ref()?.of else {
                return None;
            };
            let about = d.about(&d.in_view().chat.session);
            about.attachments.iter().find(|a| a.id == *id).cloned()
        });
        let head = div()
            .h(px(52.))
            .px_4()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(l.line)
            .child(
                div()
                    .id("back")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .text_size(px(12.5))
                    .text_color(l.faint)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(l.text))
                    .on_click(self.sends(|| Action::ClosePage, cx))
                    .reach(&l)
                    .child(
                        icon("chevron-right", 12.)
                            .text_color(l.faint)
                            .with_transformation(gpui::Transformation::rotate(gpui::percentage(
                                0.5,
                            ))),
                    )
                    .child("Conversation"),
            )
            .when(matches!(of, PageOf::Pull(_)), |e| {
                e.child(label(word.to_owned(), ground))
            })
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when(!about.is_empty(), |e| {
                        e.child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .line_height(px(15.))
                                .text_color(l.faint)
                                .child(about),
                        )
                    }),
            )
            .children(counts.map(|(a, d)| plus_minus(a as u64, d as u64, &l)))
            .child(div().flex_1())
            .children(self.unfinished())
            .children(self.files_word(cx))
            .children(self.split_word(cx).filter(|_| !narrow))
            .when(!url.is_empty(), |e| {
                e.child(
                    button("open-page", "Open on GitHub")
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
            .children(unsent.as_ref().filter(|u| !u.1.is_empty()).map(|(_, why)| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(l.bad)
                    .child(why.clone())
            }))
            .when(posts, |e| {
                e.child(
                    button("post-notes", "Post on GitHub…")
                        .on_click(self.sends(|| Action::PostNotes, cx)),
                )
            })
            .children(unsent.map(|(n, _)| {
                div()
                    .id("send-notes")
                    .h(px(28.))
                    .px_3()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .rounded(px(7.))
                    .bg(l.accent)
                    .text_color(l.on_accent)
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .on_click(self.sends(|| Action::SendNotes, cx))
                    .reach_on(l.on_accent)
                    .child(format!("Send {n}"))
            }))
            .children(again.map(|a| {
                button("read-again", "Read again").on_click(self.sends(
                    move || Action::Pull {
                        attachment: a.clone(),
                        again: true,
                    },
                    cx,
                ))
            }));
        let body = match state {
            Err(why) => div()
                .flex_1()
                .p_6()
                .text_color(l.faint)
                .child(why)
                .into_any_element(),
            Ok(_) => self.pieces(),
        };
        Some(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(head)
                .child(body)
                .into_any_element(),
        )
    }
}
