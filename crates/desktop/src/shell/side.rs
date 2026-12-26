//! The sessions, as a tree.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use gpui::base::{Input, Scrollbar};
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, Hsla, SharedString, Window, div, px, uniform_list,
};

use super::reach::Reach as _;
use super::room::Drawer;
use super::{Shell, icon};
use crate::aside::Purpose;
use crate::desk::{Action, Desk, Do, Linked};
use crate::look::Look;
use crate::machines::{Fleet, short};
use crate::tree::{Calls, Group, Node, Row, rows};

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

/// A session on its way to another place in the tree.
struct Dragged {
    session: String,
    title: String,
}

/// What shows under the mouse meanwhile.
struct Carried(String, Look);

impl Render for Carried {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .max_w(px(SIDE))
            .truncate()
            .rounded(px(6.))
            .bg(self.1.raised)
            .border_1()
            .border_color(self.1.line)
            .text_size(px(13.))
            .text_color(self.1.text)
            .child(self.0.clone())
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
            d.plan.sheet.is_some(),
            &self.held,
        )
            .hash(&mut h);
        for t in &d.talks {
            (t.id, &t.chat.session, &t.chat.title, &t.parent).hash(&mut h);
            (t.chat.has_talk(), t.chat.busy, t.chat.questions.len()).hash(&mut h);
        }
        let now = h.finish();
        if self.rows_of != now {
            self.rows_of = now;
            self.rows = Rc::new(rows(d, &self.held));
        }
    }

    /// The mouse came over the sessions, or left them.
    fn hold_rows(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let there = |r: &Row| match r {
            Row::Session(n) => Some(n.session.clone()),
            _ => None,
        };
        self.held = if on {
            self.rows.iter().filter_map(there).collect()
        } else {
            Vec::new()
        };
        self.keep_step(window, cx);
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
            .key_context("Tree")
            .track_focus(&self.tree)
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                let plain = !e.keystroke.modifiers.modified();
                if plain
                    && this.tree.is_focused(window)
                    && this.tree_key(&e.keystroke.key, window, cx)
                {
                    cx.stop_propagation();
                }
            }))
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
                    .child(
                        div()
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(|this, _, window, cx| {
                                    // Or the button would have the keys, and not the box.
                                    window.prevent_default();
                                    let new = Action::Palette(Some(Purpose::New));
                                    this.send(new, window, cx);
                                }),
                            )
                            .child(self.button("new-session", "plus", false, cx, || Action::Add)),
                    ),
            )
            .children(self.todo_lines(cx))
            .child(
                div()
                    .id("sessions-area")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .on_hover(cx.listener(|this, on, window, cx| this.hold_rows(*on, window, cx)))
                    .child(rows)
                    .child(bar),
            )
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
        let away = self.button("archive-screen", "archive", false, cx, || Action::Archive);
        div()
            .p(px(6.))
            .flex()
            .flex_none()
            .items_center()
            .child(away)
            .child(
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
                    .reach(&l)
                    .child(icon("gear", 15.).text_color(l.faint))
                    .child(div().flex_1())
                    .children(state.map(|(text, color)| {
                        div().text_size(px(12.)).text_color(color).child(text)
                    })),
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
            .reach(&l)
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
            .relative()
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
            Row::Head {
                key,
                name,
                open,
                calls,
            } => {
                let key = *key;
                line.gap_1()
                    .px_1()
                    .drag_over::<Dragged>(move |s, _, _, _| s.bg(l.accent.opacity(0.18)))
                    .on_drop(cx.listener(|this, d: &Dragged, window, cx| {
                        this.move_under(d, "-", window, cx);
                    }))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(l.faint)
                    .cursor_pointer()
                    .on_click(self.sends(move || Action::Fold(key.to_owned()), cx))
                    .child(self.arrow(*open))
                    .child(div().flex_1().child(*name))
                    .children(
                        calls
                            .iter()
                            .enumerate()
                            .map(|(i, c)| self.calls(i, c, calls.len() > 1, cx)),
                    )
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
                let (up, on) = (*up, *on);
                let here = name.is_empty();
                line.cursor_pointer()
                    .when(on, |e| e.bg(l.line))
                    .hover(move |s| s.bg(l.hover))
                    .on_click(self.sends(
                        move || {
                            if up || on {
                                Action::OnlyOn(only.clone())
                            } else {
                                Action::Fleet(Fleet::Menu(only.clone()))
                            }
                        },
                        cx,
                    ))
                    .child(icon("machine", 14.).text_color(if up { l.quiet } else { l.faint }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(if up { l.text } else { l.faint })
                            .child(if here {
                                "This computer".to_owned()
                            } else {
                                short(name)
                            }),
                    )
                    .child(div().text_size(px(12.)).text_color(l.warn).child(*about))
                    .when(*n > 0, |e| e.child(count(*n)))
                    .into_any_element()
            }
            Row::Session(n) => self.session(line, at, n, cx),
        }
    }

    /// How many sessions wait, work or failed. A click goes to the one, or shows only those. The
    /// most pressing is named; the others are a dot and a number, for want of room.
    fn calls(&self, at: usize, c: &Calls, others: bool, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let group = c.group;
        // Beside others there is less room.
        let name = match group {
            Group::Asks if others => "Waiting",
            _ => group.name(),
        };
        let go = c.one.as_ref().filter(|_| !c.on).map(|n| n.go());
        let go = go.unwrap_or(Action::Only(group));
        div()
            .id(("calls", at))
            .h(px(20.))
            .px(px(3.))
            .flex()
            // The words give way where the numbers need the room.
            .when(at > 0, gpui::Styled::flex_none)
            .min_w_0()
            .items_center()
            .gap(px(4.))
            .rounded(px(5.))
            .font_weight(FontWeight::NORMAL)
            .text_color(if at == 0 { l.text } else { l.quiet })
            .when(c.on, |e| e.bg(l.line))
            .hover(move |s| s.bg(l.hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.send(go.clone(), window, cx);
            }))
            .child(dot(Some(color_of(group, &l)), 7.))
            .when(at == 0 || c.on, |e| {
                e.child(div().min_w_0().truncate().child(name))
            })
            .when(c.count > 0, |e| e.child(c.count.to_string()))
            .into_any_element()
    }

    /// Puts what was dragged under another session, or with `-` at the top.
    fn move_under(&mut self, d: &Dragged, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (from, there) = self.store.with_state(|s| {
            let host = |id: &str| s.host_of(id);
            (host(&d.session), host(to))
        });
        if to != "-" && from != there {
            return self.send(
                Action::Say("A session stays on the machine that it runs on.".into()),
                window,
                cx,
            );
        }
        let change = cheaphand_protocol::AboutChange::Move { parent: to.into() };
        let session = d.session.clone();
        self.send(Action::Change { session, change }, window, cx);
    }

    /// Which session a line is, for the keys.
    fn node_at(&self, at: usize) -> Option<&Node> {
        match self.rows.get(at) {
            Some(Row::Session(n)) => Some(n),
            _ => None,
        }
    }

    /// Puts the keys on the tree, at the session in view.
    pub(super) fn on_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.split(window).0 && self.drawer != Some(Drawer::Sessions) {
            self.send(Action::Sidebar, window, cx);
        }
        self.tree_at_front(cx);
        self.tree.focus(window, cx);
    }

    /// The keys, when they come to the tree, begin at the session in view.
    pub(super) fn tree_at_front(&mut self, cx: &mut Context<Self>) {
        let front = |r: &Row| matches!(r, Row::Session(n) if n.front);
        let first = |r: &Row| matches!(r, Row::Session(_));
        let at = self.rows.iter().position(front);
        let at = at.or_else(|| self.rows.iter().position(first));
        self.tree_at = at
            .and_then(|at| self.node_at(at))
            .map(|n| n.session.clone());
        cx.notify();
    }

    fn tree_row(&self) -> Option<(usize, Node)> {
        let id = self.tree_at.as_ref()?;
        let is = |r: &Row| matches!(r, Row::Session(n) if n.session == *id);
        let at = self.rows.iter().position(is)?;
        Some((at, self.node_at(at)?.clone()))
    }

    /// A key that was pressed while the tree has them.
    pub(super) fn tree_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((at, n)) = self.tree_row() else {
            if matches!(key, "up" | "down") {
                self.on_tree(window, cx);
                return self.tree_at.is_some();
            }
            return false;
        };
        let id = n.session.clone();
        let mut to = None;
        match key {
            "down" => to = (at + 1..self.rows.len()).find(|i| self.node_at(*i).is_some()),
            "up" => to = (0..at).rev().find(|i| self.node_at(*i).is_some()),
            "home" => to = (0..at).find(|i| self.node_at(*i).is_some()),
            "end" => {
                to = (at + 1..self.rows.len())
                    .rev()
                    .find(|i| self.node_at(*i).is_some())
            }
            "right" if n.under && !n.open => self.send(Action::Fold(id), window, cx),
            "right" if n.under => to = Some(at + 1),
            "left" if n.under && n.open => self.send(Action::Fold(id), window, cx),
            "left" => {
                to = (0..at)
                    .rev()
                    .find(|i| self.node_at(*i).is_some_and(|o| o.depth < n.depth));
            }
            "enter" => {
                self.send(n.go(), window, cx);
                self.write_on(window, cx);
            }
            "space" | "menu" => self.send(Action::Row(id), window, cx),
            "n" => {
                self.send(Action::Under(id), window, cx);
                self.write_on(window, cx);
            }
            "a" => self.send(
                Action::Away {
                    session: id,
                    on: true,
                },
                window,
                cx,
            ),
            "delete" | "backspace" => {
                self.send(Action::Remove(id), window, cx);
                self.write_on(window, cx);
            }
            "f2" => {
                self.send(Action::Row(id), window, cx);
                self.send(
                    Action::Palette(Some(crate::aside::Purpose::Rename)),
                    window,
                    cx,
                );
            }
            "escape" => self.write_on(window, cx),
            _ => return false,
        }
        if let Some(to) = to {
            self.tree_at = self.node_at(to).map(|n| n.session.clone());
            self.side_list
                .scroll_to_item(to, gpui::ScrollStrategy::Nearest);
        }
        cx.notify();
        true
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
        let menu = n.session.clone();
        let over = n.session.clone();
        let taken = Dragged {
            session: n.session.clone(),
            title: n.title.clone(),
        };
        let keys = self.tree_at.as_deref() == Some(n.session.as_str());
        line.gap(px(6.))
            .pl(px(4. + 16. * n.depth as f32))
            .when(keys, |e| e.border_1().border_color(l.accent))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    // Or the tree would have the keys, and not the box that this opens.
                    window.prevent_default();
                    this.send(Action::Row(menu.clone()), window, cx);
                }),
            )
            .when(!n.session.is_empty(), |e| {
                e.on_drag(taken, move |d, _, _, cx| {
                    cx.new(|_| Carried(d.title.clone(), l))
                })
            })
            .drag_over::<Dragged>(move |s, _, _, _| s.bg(l.accent.opacity(0.18)))
            .on_drop(cx.listener(move |this, d: &Dragged, window, cx| {
                if d.session != over {
                    this.move_under(d, &over, window, cx);
                }
            }))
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
                    .when(n.away && !n.front, |e| e.text_color(l.faint))
                    .child(SharedString::from(n.title.clone())),
            )
            .when(!n.apart.is_empty(), |e| {
                e.child(
                    div()
                        .flex_none()
                        .max_w(px(72.))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(if n.front { l.on_accent } else { l.faint })
                        .child(SharedString::from(n.apart.clone())),
                )
            })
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
                        .child(short(&n.host)),
                )
            })
            .child(
                div()
                    .id(("under", at))
                    .size(px(20.))
                    // It takes no room: what is only laid out while the mouse is there can go
                    // between the two steps of a frame.
                    .absolute()
                    .right(px(4.))
                    .flex()
                    .bg(if n.front { l.picked } else { l.side })
                    .invisible()
                    .group_hover("row", |s| s.visible())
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
    use crate::tree::ago;

    #[test]
    fn times_are_short() {
        let shown = [0, 59_999, 60_000, 3_600_000, 90_000_000, 1_300_000_000].map(ago);
        assert_eq!(shown, ["now", "now", "1m", "1h", "1d", "2w"]);
    }
}
