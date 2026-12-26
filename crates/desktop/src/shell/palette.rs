//! The box over the window: going to a session, and what is asked for the panel.

use crate::look::{px, unzoomed};
use gpui::base::Input;
use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, ScrollEvent, Window, div};

use super::side::{color_of, dot};
use super::{Shell, icon, once};
use crate::aside::Purpose;
use crate::desk::Action;

const ROW: f32 = 34.;
const SHOWN: usize = 9;
/// What can be done with a session fits on it as a whole.
const MOST: usize = 16;
/// How high the window is without the lines.
const BESIDE: f32 = 175.;

impl Shell {
    pub(super) fn palette(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let (palette, offers, why, meant) = store.with_state(|d| {
            let meant = d.title_of(d.meant());
            (d.palette.clone(), d.offers(), d.why_of_palette(), meant)
        });
        let p = palette?;
        let (word, _, about) = p.purpose.words();
        let reason = !why.is_empty();
        let about = match p.purpose {
            _ if reason => why,
            // The tree doesn't show which line that was.
            Purpose::Row => format!("Do something with \"{meant}\""),
            _ => about.to_owned(),
        };
        // The one that is picked stays in view.
        let room = unzoomed(window.viewport_size().height) - BESIDE;
        let most = if p.purpose == Purpose::Row {
            MOST
        } else {
            SHOWN
        };
        let shown = ((room / ROW) as usize).clamp(1, most);
        let from = (p.at + 1).saturating_sub(shown);
        let (empty, count) = (offers.is_empty(), offers.len());
        let lines = offers.into_iter().enumerate().skip(from).take(shown);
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
                // What it leads to may be a list too, with something else under the mouse.
                .on_click(once(self.sends(move || Action::Take(i), cx)))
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
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, window, cx| {
                let went = e.delta.pixel_delta(px(ROW)).y / px(ROW);
                this.wheel = if this.wheel * went < 0. {
                    went
                } else {
                    this.wheel + went
                };
                // It ends where the lines do.
                while this.wheel.abs() >= 1. {
                    let back = this.wheel > 0.;
                    this.wheel -= this.wheel.signum();
                    let at = this.store.with_state(|d| d.palette.as_ref().map(|p| p.at));
                    let there = at.is_some_and(|at| if back { at > 0 } else { at + 1 < count });
                    if there {
                        this.send(Action::StepOffer { back }, window, cx);
                    }
                }
            }))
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
                            .child(if p.before.is_some() {
                                "esc back"
                            } else {
                                "esc"
                            }),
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
