//! The sessions, as a tree.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use gpui::base::{Input, Scrollbar};
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, Hsla, SharedString, Window, div, px, uniform_list,
};

use super::{Shell, icon};
use crate::desk::{Action, Desk, Do, Linked};
use crate::look::Look;
use crate::tree::{Group, Node, Row, rows};

pub(super) const ROW: f32 = 28.;
pub(super) const SIDE: f32 = 256.;

/// The color of a group's dot.
pub(super) fn color_of(g: Group, l: &Look) -> Hsla {
    match g {
        Group::Asks => l.warn,
        Group::Works => l.accent,
        Group::Failed => l.bad,
        Group::Open => l.faint.opacity(0.8),
        Group::Shelved => l.violet,
        Group::Done => l.good,
        Group::Archived => l.faint.opacity(0.45),
    }
}

/// How long ago something was, in as few letters as say it.
pub(super) fn ago(ms: u64) -> String {
    let m = ms / 60_000;
    match m {
        0 => "now".to_owned(),
        1..60 => format!("{m}m"),
        60..1440 => format!("{}h", m / 60),
        1440..10_080 => format!("{}d", m / 1440),
        _ => format!("{}w", m / 10_080),
    }
}

impl Shell {
    /// Makes the lines anew if what they are made of changed.
    pub(super) fn rows_in_step(&mut self, d: &Desk) {
        let mut h = DefaultHasher::new();
        (
            d.listed,
            d.listed_at,
            d.front,
            &d.sought,
            d.only,
            d.folds,
            d.archive.is_some(),
        )
            .hash(&mut h);
        for t in &d.talks {
            (t.id, &t.chat.session, &t.chat.title, t.unseen, &t.parent).hash(&mut h);
            (t.chat.has_talk(), t.chat.busy, t.chat.questions.len()).hash(&mut h);
        }
        let now = h.finish();
        if self.rows_of != now {
            self.rows_of = now;
            self.rows = Rc::new(rows(d));
        }
    }

    pub(super) fn sidebar(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let linked = self.store.with_state(|d| d.linked.clone());
        let n = self.rows.len();
        let rows = uniform_list(
            "sessions",
            n,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let rows = this.rows.clone();
                range.map(|i| this.row(i, &rows[i], cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.side_list)
        .size_full()
        .px_2();
        let bar = Scrollbar::vertical(&self.side_list).id("sessions-bar");
        div()
            .w(px(SIDE))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(l.side)
            .border_r_1()
            .border_color(l.line)
            .child(
                div()
                    .px_2()
                    .pt(px(10.))
                    .pb_2()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .h(px(28.))
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded(px(7.))
                            .bg(l.field)
                            .text_size(px(13.))
                            .child(icon("search", 14.).text_color(l.faint))
                            .child(div().flex_1().min_w_0().child(Input::new(&self.search)))
                            .child(div().text_size(px(12.)).text_color(l.faint).child(
                                if cfg!(target_os = "macos") {
                                    "⌘K"
                                } else {
                                    "Ctrl K"
                                },
                            )),
                    )
                    .child(self.button("new-session", "plus", false, cx, || Action::Add)),
            )
            .child(div().relative().flex_1().min_h_0().child(rows).child(bar))
            .child(self.foot(&linked, cx))
            .into_any_element()
    }

    fn foot(&self, linked: &Linked, cx: &Context<Self>) -> impl IntoElement {
        let l = self.look;
        let settings = self.does(Do::Slash("settings".into()), cx);
        let state = match linked {
            Linked::Up => None,
            Linked::Starting => Some(("Connecting", l.faint)),
            Linked::Failed(_) => Some(("No server", l.bad)),
        };
        div().p(px(6.)).flex().flex_none().items_center().child(
            div()
                .id("settings")
                .h(px(ROW))
                .px_2()
                .flex()
                .flex_1()
                .items_center()
                .gap_2()
                .rounded(px(7.))
                .text_size(px(13.))
                .text_color(l.quiet)
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .on_click(settings)
                .child(icon("gear", 15.).text_color(l.faint))
                .child(div().flex_1())
                .children(
                    state.map(|(text, color)| {
                        div().text_size(px(12.)).text_color(color).child(text)
                    }),
                ),
        )
    }

    /// A small button that is only a picture, pressed in while what it shows is there.
    pub(super) fn button(
        &self,
        id: &'static str,
        name: &'static str,
        on: bool,
        cx: &Context<Self>,
        action: fn() -> Action,
    ) -> impl IntoElement + use<> {
        let l = self.look;
        div()
            .id(id)
            .size(px(28.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(7.))
            .cursor_pointer()
            .when(on, |e| e.bg(l.line))
            .hover(move |s| s.bg(l.hover))
            .on_click(self.sends(action, cx))
            .child(icon(name, 16.).text_color(if on { l.text } else { l.quiet }))
    }

    /// The arrow before something that folds.
    pub(super) fn arrow(&self, open: bool) -> gpui::Svg {
        let name = if open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        icon(name, 12.).text_color(self.look.faint)
    }

    fn row(&self, at: usize, row: &Row, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let line = div()
            .id(("row", at))
            .group("row")
            .h(px(ROW))
            .w_full()
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(6.))
            .text_size(px(13.));
        let count = |n: usize| {
            div()
                .flex_none()
                .text_size(px(12.))
                .text_color(l.faint)
                .child(n.to_string())
        };
        match row {
            Row::Gap => div().h(px(ROW)).into_any_element(),
            Row::Head { key, name, open } => {
                let key = *key;
                line.gap_1()
                    .px_1()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(l.faint)
                    .cursor_pointer()
                    .on_click(self.sends(move || Action::Fold(key.to_owned()), cx))
                    .child(self.arrow(*open))
                    .child(*name)
                    .into_any_element()
            }
            Row::Group {
                group,
                count: n,
                on,
            } => {
                let group = *group;
                line.cursor_pointer()
                    .when(*on, |e| e.bg(l.line))
                    .hover(move |s| s.bg(l.hover))
                    .on_click(self.sends(move || Action::Only(group), cx))
                    .child(dot(Some(color_of(group, &l)), 8.))
                    .child(
                        div()
                            .flex_1()
                            .text_color(if *n == 0 { l.faint } else { l.text })
                            .child(group.name()),
                    )
                    .when(*n > 0, |e| e.child(count(*n)))
                    .into_any_element()
            }
            Row::Machine {
                name,
                about,
                up,
                count: n,
                on,
            } => {
                let only = name.clone();
                let here = name.is_empty();
                line.cursor_pointer()
                    .when(*on, |e| e.bg(l.line))
                    .hover(move |s| s.bg(l.hover))
                    .on_click(self.sends(move || Action::OnlyOn(only.clone()), cx))
                    .child(icon("machine", 14.).text_color(if *up { l.quiet } else { l.faint }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(if *up { l.text } else { l.faint })
                            .child(if here { "This computer" } else { name }.to_owned()),
                    )
                    .child(div().text_size(px(12.)).text_color(l.warn).child(*about))
                    .when(*n > 0, |e| e.child(count(*n)))
                    .into_any_element()
            }
            Row::Session(n) => self.session(line, at, n, cx),
        }
    }

    fn session(
        &self,
        line: gpui::Stateful<gpui::Div>,
        at: usize,
        n: &Node,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let go = n.clone();
        let fold = n.session.clone();
        let new = n.session.clone();
        let mut color = color_of(n.group, &l);
        if n.group == Group::Works {
            color = color.opacity(self.pulse());
        }
        let text = if n.front {
            l.on_accent
        } else if matches!(n.group, Group::Archived | Group::Done | Group::Shelved) {
            l.faint
        } else {
            l.text
        };
        line.gap(px(6.))
            .pl(px(4. + 16. * n.depth as f32))
            .cursor_pointer()
            .text_color(text)
            .when(n.front, |e| e.bg(l.picked))
            .when(!n.front, |e| e.hover(move |s| s.bg(l.hover)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.send(go.go(), window, cx);
                this.write_on(window, cx);
            }))
            .child(
                div()
                    .id(("fold-under", at))
                    .size(px(12.))
                    .flex_none()
                    .when(n.under, |e| {
                        e.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.send(Action::Fold(fold.clone()), window, cx);
                        }))
                        .child(
                            self.arrow(n.open)
                                .when(n.front, |e| e.text_color(l.on_accent)),
                        )
                    }),
            )
            .child(
                div()
                    .size(px(8.))
                    .flex_none()
                    .rounded_full()
                    .when(n.group.calls(), |e| {
                        e.bg(color)
                            .when(n.front, |e| e.border_1().border_color(l.on_accent))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(n.unseen, |e| e.font_weight(FontWeight::SEMIBOLD))
                    .child(SharedString::from(n.title.clone())),
            )
            .when(n.made, |e| {
                let color = if n.front { l.on_accent } else { l.faint };
                e.child(icon("bot", 13.).text_color(color))
            })
            .when(!n.host.is_empty(), |e| {
                e.child(
                    div()
                        .flex_none()
                        .max_w(px(80.))
                        .truncate()
                        .px(px(5.))
                        .rounded(px(4.))
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .when(!n.front, |e| e.bg(l.line).text_color(l.quiet))
                        .when(n.front, |e| e.bg(l.on_accent.opacity(0.18)))
                        .child(n.host.clone()),
                )
            })
            .child(
                div()
                    .id(("under", at))
                    .size(px(18.))
                    .hidden()
                    .group_hover("row", |s| s.flex())
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .hover(move |s| s.bg(l.line))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.send(Action::Under(new.clone()), window, cx);
                        this.write_on(window, cx);
                    }))
                    .child(icon("plus", 13.).text_color(if n.front {
                        l.on_accent
                    } else {
                        l.quiet
                    })),
            )
            .when(n.forked, |e| {
                e.child(
                    div()
                        .flex_none()
                        .text_size(px(11.5))
                        .text_color(if n.front { l.on_accent } else { l.faint })
                        .child("fork"),
                )
            })
            .when(n.unseen, |e| {
                e.child(
                    div()
                        .px(px(6.))
                        .rounded_full()
                        .bg(l.accent)
                        .text_size(px(10.5))
                        .line_height(px(16.))
                        .flex_none()
                        .text_color(l.on_accent)
                        .child("new"),
                )
            })
            .into_any_element()
    }

    /// How strong something shows that is at work, which comes and goes.
    pub(super) fn pulse(&self) -> f32 {
        let now = self.store.with_state(|d| d.in_view().chat.now);
        let phase = (now / 100 % 12) as f32 / 12.;
        0.65 + 0.35 * (phase * std::f32::consts::TAU).cos()
    }
}

/// A round spot of a color, or the room for one.
pub(super) fn dot(color: Option<Hsla>, size: f32) -> impl IntoElement + use<> {
    div()
        .size(px(size))
        .flex_none()
        .rounded_full()
        .when_some(color, gpui::Styled::bg)
}

/// The words and the color for what is wrong with the server.
pub(super) fn trouble(linked: &Linked, l: &Look) -> Option<(String, Hsla)> {
    match linked {
        Linked::Failed(why) => Some((why.clone(), l.bad)),
        Linked::Starting | Linked::Up => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_short() {
        let shown = [0, 59_999, 60_000, 3_600_000, 90_000_000, 1_300_000_000].map(ago);
        assert_eq!(shown, ["now", "now", "1m", "1h", "1d", "2w"]);
    }
}
