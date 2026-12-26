//! The box over the window: going to a session, and what is asked for the panel.

use gpui::base::Input;
use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, Context, FontWeight, Window, div, px};

use super::side::{color_of, dot};
use super::{Shell, icon};
use crate::aside::Purpose;
use crate::desk::Action;

const ROW: f32 = 34.;
const SHOWN: usize = 9;

impl Shell {
    pub(super) fn palette(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let (palette, offers, why) =
            store.with_state(|d| (d.palette.clone(), d.offers(), d.why_of_palette()));
        let p = palette?;
        let (word, _, about) = p.purpose.words();
        let reason = !why.is_empty();
        let about = if why.is_empty() {
            about.to_owned()
        } else {
            why
        };
        // The one that is picked stays in view.
        let from = (p.at + 1).saturating_sub(SHOWN);
        let empty = offers.is_empty();
        let lines = offers.into_iter().enumerate().skip(from).take(SHOWN);
        let lines = lines.map(|(i, o)| {
            let on = i == p.at;
            div()
                .id(("offer", i))
                .h(px(ROW))
                .px_3()
                .flex()
                .items_center()
                .gap_3()
                .rounded(px(7.))
                .cursor_pointer()
                .when(on, |e| e.bg(l.picked).text_color(l.on_accent))
                .when(!on, |e| e.hover(move |s| s.bg(l.hover)))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.send(Action::Take(i), window, cx);
                }))
                .when(!o.icon.is_empty(), |e| {
                    e.child(icon(o.icon, 15.).text_color(if on { l.on_accent } else { l.quiet }))
                })
                .when_some(o.group, |e, g| e.child(dot(Some(color_of(g, &l)), 8.)))
                .child(div().max_w(px(380.)).min_w_0().truncate().child(o.label))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(40.))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(if on {
                            l.on_accent.opacity(0.8)
                        } else {
                            l.faint
                        })
                        .child(o.hint),
                )
        });
        let lines: Vec<_> = lines.collect();
        let nothing = if p.text.trim().is_empty() {
            (p.purpose == Purpose::Agents).then_some("This session has none.")
        } else {
            Some("Nothing fits.")
        };
        let nothing = nothing.filter(|_| empty);
        let key = |k: &'static str, what: &'static str| div().flex().gap_1().child(k).child(what);
        let inner = div()
            .key_context("Palette")
            .occlude()
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_color(l.line)
            .bg(l.ground)
            .shadow_2xl()
            .overflow_hidden()
            .child(
                div()
                    .h(px(50.))
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .border_b_1()
                    .border_color(l.line)
                    .child(icon("search", 16.).text_color(l.quiet))
                    .when(!word.is_empty(), |e| {
                        e.child(
                            div()
                                .px_2()
                                .flex_none()
                                .rounded(px(5.))
                                .bg(l.accent.opacity(0.13))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(l.accent)
                                .child(word),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.5))
                            .child(Input::new(&self.ask)),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(l.line)
                            .text_size(px(11.))
                            .text_color(l.faint)
                            .child("esc"),
                    ),
            )
            .when(!lines.is_empty(), |e| {
                e.child(div().p(px(6.)).children(lines))
            })
            .children(nothing.map(|why| div().px_4().py_3().text_color(l.faint).child(why)))
            .child(
                div()
                    .min_h(px(32.))
                    .py_1()
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_4()
                    .bg(l.panel)
                    .border_t_1()
                    .border_color(l.line)
                    .text_size(px(12.))
                    .text_color(l.faint)
                    .child(key("↑↓", "to move"))
                    .child(key("↵", "to take"))
                    .child({
                        // A reason has to be read whole.
                        let about = div().flex_1().min_w_0().child(about);
                        if reason { about } else { about.truncate() }
                    }),
            );
        Some(
            div()
                .id("veil")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(68.))
                .px_4()
                .bg(l.side.opacity(0.6))
                .occlude()
                .on_click(self.sends(|| Action::Palette(None), cx))
                .child(
                    div()
                        .id("palette")
                        .min_w_0()
                        .w(px(600.))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(inner),
                )
                .into_any_element(),
        )
    }
}
