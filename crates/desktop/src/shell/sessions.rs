//! The table of sessions: where they are from, and what tells them apart in columns.

use cheaphand_text::first_line;
use cheaphand_view::{Item, OURS, Row, SessionTable, Sort, plain_command};
use gpui::prelude::*;
use gpui::{ClickEvent, Context, FontWeight, div};

use super::Shell;
use super::below::pill_of;
use super::side::ROW;
use crate::desk::Do;
use crate::look::{Look, px};

const USED: f32 = 88.;
const CREATED: f32 = 70.;
const FROM: f32 = 84.;
const PLACE: f32 = 190.;

/// A cell of a column. The folder gives way first where it is narrow.
fn cell(wide: f32, text: impl Into<gpui::SharedString>) -> gpui::Div {
    let d = div().w(px(wide)).truncate().child(text.into());
    if wide >= PLACE {
        d.min_w_0().flex_shrink(4.)
    } else {
        d.flex_none()
    }
}

/// The names of the columns, that by which they are ordered marked.
pub(super) fn head_of(l: &Look, sort: Sort) -> impl IntoElement + use<> {
    let l = *l;
    let one = |wide: f32, name: &'static str, by: bool| {
        cell(wide, name).when(by, |e| {
            e.text_color(l.accent).font_weight(FontWeight::MEDIUM)
        })
    };
    div()
        .mx_1()
        .px_2()
        .h(px(24.))
        .flex()
        .items_center()
        .gap_3()
        .text_size(px(11.5))
        .text_color(l.faint)
        .child(div().flex_1().min_w(px(120.)).child("Session"))
        // By relevance the last used come first in each folder.
        .child(one(USED, "Last updated", sort != Sort::Created))
        .child(one(CREATED, "Created", sort == Sort::Created))
        .child(one(FROM, "From", false))
        .child(one(PLACE, "Location", false))
}

pub(super) fn line_of(
    l: &Look,
    at: usize,
    on: bool,
    item: &Item,
    r: &Row,
) -> gpui::Stateful<gpui::Div> {
    let l = *l;
    let label = first_line(&plain_command(&item.label), 300);
    let from = if r.from.is_empty() { OURS } else { &r.from };
    let cant = matches!(item.pick, cheaphand_view::Pick::Cant(_));
    div()
        .id(("choice", at))
        .h(px(ROW))
        .w_full()
        .px_2()
        .flex()
        .items_center()
        .gap_3()
        .rounded(px(7.))
        .text_size(px(12.))
        .text_color(l.faint)
        .cursor_pointer()
        .when(on, |e| e.bg(l.hover))
        .hover(move |s| s.bg(l.hover))
        .child(
            div()
                .flex_1()
                .min_w(px(120.))
                .truncate()
                .text_size(px(13.))
                .text_color(match (on, cant) {
                    (true, _) => l.accent,
                    (_, true) => l.faint,
                    _ => l.text,
                })
                .when(item.unread, |e| e.font_weight(FontWeight::SEMIBOLD))
                .child(label),
        )
        .child(cell(USED, r.used_said.clone()))
        .child(cell(CREATED, r.created_said.clone()))
        .child(cell(FROM, from.to_owned()).text_color(l.quiet))
        .child(cell(PLACE, plain_command(&r.place).into_owned()))
}

impl Shell {
    /// Where the sessions are from, to pick one of them, and how many show.
    pub(super) fn sources(
        &self,
        t: &SessionTable,
        shown: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let l = self.look;
        let one = |(n, name): (usize, &String)| {
            pill_of(&l, ("source", n), n == t.source, name).on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    this.on_list(Do::Source(n), window, cx);
                },
            ))
        };
        let pills: Vec<_> = t.sources.iter().enumerate().map(one).collect();
        div()
            .px(px(6.))
            .pb_1()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(pills),
            )
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .text_size(px(11.5))
                    .text_color(l.faint)
                    .child(cheaphand_text::plural(shown, "session")),
            )
    }

    /// The id of the chosen session, which a click copies.
    pub(super) fn id_line(&self, id: &str, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let whole = id.to_owned();
        div()
            .id("session-id")
            .px_3()
            .pb_1()
            .flex()
            .gap_2()
            .text_size(px(12.))
            .text_color(l.faint)
            .cursor_pointer()
            .hover(move |s| s.text_color(l.text))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let copy = Do::Copy(whole.clone(), "the session's ID".to_owned());
                this.on_list(copy, window, cx);
            }))
            .child(format!("ID {id}"))
            .child(div().text_color(l.accent).child("Copy"))
    }
}
