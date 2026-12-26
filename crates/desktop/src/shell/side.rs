//! The sessions, as a tree.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use cheaphand_protocol::{IntentChange, NewIntent};
use cheaphand_view::intents::{IntentAsk, Mark};
use gpui::base::{Input, Scrollbar};
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, Hsla, Pixels, Point, SharedString, Window, div,
    px, uniform_list,
};

use super::intents::{chip, mark};
use super::reach::Reach as _;
use super::room::Drawer;
use super::{Shell, icon};
use crate::aside::Purpose;
use crate::carry::Carrying;
use crate::desk::{Action, Desk, Do, Linked};
use crate::intents::{Deed, Shift};
use crate::look::{Look, SANS};
use crate::machines::{Fleet, short};
use crate::subs::{Of, Sub, Turn};
use crate::tree::{At, Calls, Group, Node, Row, rows};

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
struct Carried(String, Look, Point<Pixels>);

impl Render for Carried {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // Beside the pointer, so that what it would land on can be read.
        let name = div()
            .px_2()
            .py_1()
            .max_w(px(SIDE))
            .truncate()
            .rounded(px(6.))
            .bg(self.1.raised)
            .border_1()
            .border_color(self.1.line)
            .font_family(SANS)
            .text_size(px(13.))
            .text_color(self.1.text)
            .child(self.0.clone());
        div()
            .pl(self.2.x + px(14.))
            .pt(self.2.y + px(10.))
            .child(name)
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
            d.plan.inbox,
            d.plan.rev,
            &self.held,
        )
            .hash(&mut h);
        for t in &d.talks {
            (t.id, &t.chat.session, &t.chat.title, &t.parent).hash(&mut h);
            (t.chat.has_talk(), t.chat.busy, t.chat.questions.len()).hash(&mut h);
            t.chat.draft().is_empty().hash(&mut h);
        }
        // What stands under it is there for as long as it is in view.
        let c = &d.in_view().chat;
        d.subs(&c.session, &c.cwd, &[]).hash(&mut h);
        let now = h.finish();
        if self.rows_of == now {
            return;
        }
        self.rows_of = now;
        self.rows = Rc::new(rows(d, &self.held));
        if !self.held.is_empty() {
            // What came meanwhile stays too, so that nothing moves away from under the mouse.
            let had: HashSet<&At> = self.held.iter().collect();
            let new = self.rows.iter().filter_map(Row::at);
            let new: Vec<At> = new.filter(|at| !had.contains(at)).collect();
            self.held.extend(new);
        }
    }

    /// The mouse came over the sessions, or left them.
    fn hold_rows(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.held = if on {
            self.rows.iter().filter_map(Row::at).collect()
        } else {
            Vec::new()
        };
        self.keep_step(window, cx);
    }

    pub(super) fn sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // What a line opens over the window gives them back.
        self.tree_shows = self.tree.is_focused(window) || self.asked.is_some();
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
                let m = e.keystroke.modifiers;
                let key = e.keystroke.key.as_str();
                let alt = m.alt && !(m.control || m.platform || m.shift);
                let on = this.tree.is_focused(window);
                // The arrows go on while they are held. Anything else would be done to the next one.
                let moves = matches!(key, "up" | "down" | "left" | "right");
                if on && e.is_held && !moves && (alt || !m.modified())
                    || on && !m.modified() && this.tree_key(key, window, cx)
                    || on && alt && this.shift_key(key, window, cx)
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
            .children(self.plan_lines(cx))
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
            .children(self.landings(cx))
            .child(self.foot(&linked, cx))
            .into_any_element()
    }

    /// The machines, while a session is dragged that can go to one.
    fn landings(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !cx.has_active_drag() {
            self.drags.set(false);
        }
        if !self.drags.get() {
            return None;
        }
        let l = self.look;
        let all = self.store.with_state(Desk::landings);
        let row = |(at, name): (usize, String)| {
            let shown = if name.is_empty() {
                "This computer".to_owned()
            } else {
                short(&name)
            };
            self.side_line("landing", at)
                .text_color(l.quiet)
                .drag_over::<Dragged>(move |s, _, _, _| s.bg(l.accent.opacity(0.18)))
                .on_drop(cx.listener(move |this, d: &Dragged, window, cx| {
                    let it = Carrying::To {
                        session: d.session.clone(),
                        machine: name.clone(),
                        under: String::new(),
                    };
                    this.send(Action::Carry(it), window, cx);
                }))
                .child(icon("machine", 14.).text_color(l.faint))
                .child(div().min_w_0().truncate().child(shown))
        };
        let rows: Vec<_> = all.into_iter().enumerate().map(row).collect();
        let head = div()
            .px_2()
            .pb_1()
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(l.faint)
            .child("Move to");
        let out = div()
            .flex_none()
            .p(px(6.))
            .border_t_1()
            .border_color(l.line)
            .child(head)
            .children(rows);
        Some(out.into_any_element())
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

    /// A line at the left with nothing in it.
    pub(super) fn side_line(&self, name: &'static str, at: usize) -> gpui::Stateful<gpui::Div> {
        div()
            .id((name, at))
            .relative()
            .group("row")
            .h(px(ROW))
            .w_full()
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(6.))
            .text_size(px(13.))
    }

    fn row(&self, at: usize, row: &Row, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let line = self.side_line("row", at);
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
            Row::Session(n) => self.session(line, at, row, n, cx),
            Row::Through { .. } => self.through(line, row, cx),
            Row::Sub(s) => {
                let line = line.pl(px(4. + 16. * s.depth as f32));
                self.sub(line, at, row, s, cx)
            }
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
            if !self.can_move() {
                let why = "A session stays on the machine that it runs on.";
                return self.send(Action::Say(why.into()), window, cx);
            }
            let it = Carrying::To {
                session: d.session.clone(),
                machine: there,
                under: to.to_owned(),
            };
            return self.send(Action::Carry(it), window, cx);
        }
        let change = cheaphand_protocol::AboutChange::Move { parent: to.into() };
        let session = d.session.clone();
        self.send(Action::Change { session, change }, window, cx);
    }

    /// Which line it is, for the keys, where they stop there.
    fn stop_at(&self, at: usize) -> Option<At> {
        self.rows.get(at)?.at()
    }

    /// The line of what is in view.
    pub(super) fn front_row(&self) -> Option<usize> {
        self.rows.iter().position(|r| match r {
            Row::Session(n) => n.front && !n.inside,
            Row::Sub(s) => s.front,
            _ => false,
        })
    }

    /// Goes to the next line, or the one before.
    pub(super) fn step_line(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let front = self.front_row();
        let rows = self.rows.iter().enumerate();
        let rows = rows.filter(|(_, r)| !matches!(r, Row::Through { .. }));
        let rows = rows.filter_map(|(i, r)| Some((front == Some(i), r.go()?)));
        let mut all: Vec<_> = rows.collect();
        let n = all.len();
        let at = all.iter().position(|(front, _)| *front);
        let to = match (at, back) {
            _ if n == 0 => return,
            (Some(_), _) if n == 1 => return,
            (Some(at), false) => (at + 1) % n,
            (Some(at), true) => (at + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        self.send(all.swap_remove(to).1, window, cx);
    }

    /// Puts the keys on the tree, at the session in view.
    pub(super) fn on_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.split(window).0 && self.drawer != Some(Drawer::Sessions) {
            self.send(Action::Sidebar, window, cx);
        }
        self.tree_at_front(cx);
        self.tree.focus(window, cx);
    }

    /// Goes from the box that filters the sessions to the first that fits, and with `opens` into it.
    pub(super) fn leave_filter(
        &mut self,
        opens: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.rows.iter().position(|r| r.at().is_some()) else {
            return;
        };
        if opens {
            let row = self.rows[at].clone();
            return self.pick(&row, window, cx);
        }
        self.put_keys(at);
        self.tree.focus(window, cx);
        cx.notify();
    }

    /// The keys, when they come to the tree, begin at the session in view.
    pub(super) fn tree_at_front(&mut self, cx: &mut Context<Self>) {
        let first = || (0..self.rows.len()).find(|i| self.stop_at(*i).is_some());
        let at = self.front_row().or_else(first);
        if let Some(at) = at {
            self.side_list
                .scroll_to_item(at, gpui::ScrollStrategy::Nearest);
        }
        self.tree_at = at.and_then(|at| self.stop_at(at));
        cx.notify();
    }

    fn tree_row(&self) -> Option<usize> {
        let at = self.tree_at.as_ref()?;
        self.rows.iter().position(|r| r.at().as_ref() == Some(at))
    }

    /// A key that was pressed while the tree has them.
    pub(super) fn tree_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let all = self.rows.clone();
        let stops = |i: &usize| all[*i].at().is_some();
        let Some(at) = self.tree_row() else {
            // It was archived, or moved to where it doesn't show. The keys go on from there.
            let was = self.tree_was.filter(|_| self.tree_at.is_some());
            let n = self.rows.len();
            let to = match (key, was) {
                ("down", Some(at)) => (at.min(n)..n).find(stops),
                ("up", Some(at)) => (0..at.min(n)).rev().find(stops),
                ("up" | "down", None) => None,
                _ => return false,
            };
            if let Some(to) = to {
                self.put_keys(to);
                cx.notify();
            } else {
                self.on_tree(window, cx);
            }
            return self.tree_at.is_some();
        };
        self.tree_was = Some(at);
        let row = self.rows[at].clone();
        let mut to = None;
        match key {
            "down" => to = (at + 1..self.rows.len()).find(stops),
            "up" => to = (0..at).rev().find(stops),
            "home" => to = (0..at).find(stops),
            "end" => to = (at + 1..self.rows.len()).rev().find(stops),
            "left" if !matches!(&row, Row::Session(n) if n.under && n.open) => {
                let over = |i: &usize| stops(i) && self.rows[*i].depth() < row.depth();
                to = (0..at).rev().find(over);
            }
            "enter" => {
                self.enter_repeats();
                self.pick(&row, window, cx);
            }
            "escape" => self.write_on(window, cx),
            _ => {
                return match &row {
                    Row::Session(n) => self.session_key(key, at, n, window, cx),
                    Row::Sub(s) => self.sub_key(key, at, s, window, cx),
                    _ => false,
                };
            }
        }
        if let Some(to) = to {
            self.put_keys(to);
        }
        cx.notify();
        true
    }

    /// Moves the intent that the keys are on.
    fn shift_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let row = self.tree_row().map(|at| self.rows[at].clone());
        let Some(Row::Session(n)) =
            row.filter(|r| matches!(r, Row::Session(n) if n.mark.is_some()))
        else {
            return false;
        };
        let how = match key {
            "up" => Shift::Up,
            "down" => Shift::Down,
            "right" => Shift::In,
            "left" => Shift::Out,
            _ => return false,
        };
        self.deed(Deed::Shift(n.session, how), window, cx);
        true
    }

    /// The line for those that are through with what this session handed them.
    fn through(
        &self,
        line: gpui::Stateful<gpui::Div>,
        row: &Row,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let Row::Through {
            count,
            others,
            depth,
            open,
            ..
        } = row
        else {
            return line.into_any_element();
        };
        let words = if *others {
            format!("{count} more done")
        } else {
            format!("{count} done")
        };
        let go = row.go();
        line.gap(px(6.))
            .pl(px(4. + 16. * *depth as f32))
            .cursor_pointer()
            .text_color(l.faint)
            .hover(move |s| s.bg(l.hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if let Some(go) = go.clone() {
                    this.send(go, window, cx);
                }
            }))
            .child(div().size(px(12.)).flex_none().child(self.arrow(*open)))
            .child(mark(Mark::Done, None, &l))
            .child(div().flex_1().min_w_0().truncate().child(words))
            .into_any_element()
    }

    /// Puts the keys on that line.
    fn put_keys(&mut self, to: usize) {
        self.tree_at = self.stop_at(to);
        self.side_list
            .scroll_to_item(to, gpui::ScrollStrategy::Nearest);
    }

    /// Shows what a line stands for.
    fn pick(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(go) = row.go() {
            self.send(go, window, cx);
        }
        self.write_on(window, cx);
    }

    /// A key on something that belongs to a session. All that can be done with it is to be through
    /// with it.
    fn sub_key(
        &mut self,
        key: &str,
        at: usize,
        s: &Sub,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Of::Review(id) = s.of else { return false };
        if !matches!(key, "a" | "delete" | "backspace") {
            return false;
        }
        // The next one takes the keys, and not the session, which the same key would archive.
        let own =
            |i: &usize| matches!(self.rows.get(*i), Some(Row::Sub(o)) if o.session == s.session);
        let next = [Some(at + 1), at.checked_sub(1)].into_iter().flatten();
        let next = next.into_iter().find(own);
        let done = dealt(&s.session, id, s.turn != Turn::Done);
        if let Some(to) = next {
            self.put_keys(to);
        }
        self.send(done, window, cx);
        cx.notify();
        true
    }

    fn session_key(
        &mut self,
        key: &str,
        at: usize,
        n: &Node,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = n.session.clone();
        if n.mark.is_some() {
            let change = |change| {
                let session = id.clone();
                Deed::Ask(IntentAsk::Change { session, change })
            };
            let it = match key {
                "r" => Some(change(IntentChange::Ready { under: false })),
                "d" => Some(change(IntentChange::Draft)),
                "n" => Some(Deed::Ask(IntentAsk::Add(NewIntent {
                    parent: id.clone(),
                    ..NewIntent::default()
                }))),
                _ => None,
            };
            if let Some(it) = it {
                self.deed(it, window, cx);
                if key == "n" {
                    self.write_on(window, cx);
                }
                cx.notify();
                return true;
            }
        }
        match key {
            "right" if n.under && !n.open => self.send(Action::Fold(id), window, cx),
            "right" if n.under => self.put_keys(at + 1),
            "left" => self.send(Action::Fold(id), window, cx),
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
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Something that belongs to the session over it: what it is, and whose turn it is.
    pub(super) fn sub(
        &self,
        line: gpui::Stateful<gpui::Div>,
        at: usize,
        row: &Row,
        s: &Sub,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let go = row.clone();
        let quiet = if s.front { l.on_accent } else { l.faint };
        let done = s.turn == Turn::Done;
        let of = match s.of {
            Of::Review(id) => Some(id),
            _ => None,
        };
        let session = s.session.clone();
        self.shown(line, row, s.front, false)
            .when(done && !s.front, |e| e.text_color(l.faint))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pick(&go, window, cx);
            }))
            .child(icon(s.icon(), 12.).text_color(quiet))
            .child(self.sign(s))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(s.new, |e| e.font_weight(FontWeight::SEMIBOLD))
                    .child(SharedString::from(s.title.clone())),
            )
            .children(of.map(|id| {
                self.hover_button(("dealt", at), "check", s.front)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.send(dealt(&session, id, !done), window, cx);
                    }))
            }))
            .into_any_element()
    }

    /// Whose turn it is: a full spot is news, and a ring only says that it isn't done with.
    fn sign(&self, s: &Sub) -> AnyElement {
        let l = self.look;
        let spot = div().size(px(8.)).flex_none().rounded_full();
        let edge = |e: gpui::Div| e.border_1().border_color(l.on_accent);
        match s.turn {
            Turn::You if s.new || !matches!(s.of, Of::Review(_)) => {
                spot.bg(l.warn).when(s.front, edge).into_any_element()
            }
            Turn::You => spot
                .border_1()
                .border_color(if s.front { l.on_accent } else { l.warn })
                .into_any_element(),
            Turn::Agent => spot
                .bg(l.accent.opacity(self.pulse()))
                .when(s.front, edge)
                .into_any_element(),
            Turn::Done => icon("check", 10.)
                .text_color(if s.front { l.on_accent } else { l.good })
                .into_any_element(),
            Turn::Rests => spot.into_any_element(),
        }
    }

    /// A line of the tree that can be pressed: `front` for what is in view, and `over` for the
    /// session that this belongs to.
    fn shown(
        &self,
        line: gpui::Stateful<gpui::Div>,
        row: &Row,
        front: bool,
        over: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        let keys = self.tree_shows && self.tree_at.is_some() && self.tree_at == row.at();
        line.gap(px(6.))
            .when(keys, |e| e.border_1().border_color(l.accent))
            .cursor_pointer()
            .text_color(if front { l.on_accent } else { l.text })
            .when(front, |e| e.bg(l.picked))
            .when(!front && over, |e| e.bg(l.line))
            .when(!front, |e| e.hover(move |s| s.bg(l.hover)))
    }

    /// A button at the end of a line, which is there while the mouse is on that.
    fn hover_button(
        &self,
        id: (&'static str, usize),
        name: &'static str,
        front: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        div()
            .id(id)
            .size(px(20.))
            // It takes no room: what is only laid out while the mouse is there can go between the
            // two steps of a frame.
            .absolute()
            .right(px(4.))
            .flex()
            .bg(if front { l.picked } else { l.side })
            .invisible()
            .group_hover("row", |s| s.visible())
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .hover(move |s| s.bg(l.line))
            .child(icon(name, 13.).text_color(if front { l.on_accent } else { l.quiet }))
    }

    fn session(
        &self,
        line: gpui::Stateful<gpui::Div>,
        at: usize,
        row: &Row,
        n: &Node,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let go = row.clone();
        // While something of it shows, that has the color.
        let front = n.front && !n.inside;
        let fold = n.session.clone();
        let under = if n.mark.is_some() {
            Action::Intents(Deed::Ask(IntentAsk::Add(NewIntent {
                parent: n.session.clone(),
                ..NewIntent::default()
            })))
        } else {
            Action::Under(n.session.clone())
        };
        let mut color = color_of(n.group, &l);
        if n.group == Group::Works {
            color = color.opacity(self.pulse());
        }
        let put_away = matches!(n.group, Group::Archived | Group::Done | Group::Shelved)
            || n.mark == Some(Mark::Done);
        let menu = n.session.clone();
        let over = n.session.clone();
        let taken = Dragged {
            session: n.session.clone(),
            title: n.title.clone(),
        };
        self.shown(line, row, front, n.inside)
            .pl(px(4. + 16. * n.depth as f32))
            .when(!front && put_away, |e| e.text_color(l.faint))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    // Or the tree would have the keys, and not the box that this opens.
                    window.prevent_default();
                    this.send(Action::Row(menu.clone()), window, cx);
                }),
            )
            .when(!n.session.is_empty(), |e| {
                let (drags, more) = (self.drags.clone(), self.can_move());
                e.on_drag(taken, move |d, at, _, cx| {
                    drags.set(more);
                    cx.new(|_| Carried(d.title.clone(), l, at))
                })
            })
            .drag_over::<Dragged>(move |s, _, _, _| s.bg(l.accent.opacity(0.18)))
            .on_drop(cx.listener(move |this, d: &Dragged, window, cx| {
                if d.session != over {
                    this.move_under(d, &over, window, cx);
                }
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.pick(&go, window, cx);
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
                                .when(front, |e| e.text_color(l.on_accent)),
                        )
                    }),
            )
            .child(match n.mark {
                Some(m) => mark(m, front.then_some(l.on_accent), &l),
                None => div()
                    .size(px(8.))
                    .when(n.wide, |e| e.mx(px(4.)))
                    .flex_none()
                    .rounded_full()
                    .when(n.group.calls(), |e| {
                        e.bg(color)
                            .when(front, |e| e.border_1().border_color(l.on_accent))
                    }),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(n.unseen, |e| e.font_weight(FontWeight::SEMIBOLD))
                    .when(n.away && !front, |e| e.text_color(l.faint))
                    .child(SharedString::from(n.title.clone())),
            )
            .when(!n.apart.is_empty(), |e| {
                e.child(
                    div()
                        .flex_none()
                        .max_w(px(72.))
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(if front { l.on_accent } else { l.faint })
                        .child(SharedString::from(n.apart.clone())),
                )
            })
            .when(n.needs || n.settle, |e| {
                let (color, line) = if front {
                    (l.on_accent, l.on_accent.opacity(0.5))
                } else {
                    let color = if n.settle { l.accent } else { l.quiet };
                    (color, l.line)
                };
                // About what is left for the title beside the whole of it.
                let fits = 13usize.saturating_sub(2 * n.depth.saturating_sub(1));
                let whole = n.title.chars().count() <= fits;
                let word = match whole {
                    _ if n.settle => "Next",
                    true => "Needs intent",
                    false => "Intent?",
                };
                // The button for a new one under it takes its place.
                e.child(chip(word, color, line).group_hover("row", |s| s.invisible()))
            })
            .when(n.made && n.mark.is_none(), |e| {
                let color = if front { l.on_accent } else { l.faint };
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
                        .when(!front, |e| e.bg(l.line).text_color(l.quiet))
                        .when(front, |e| e.bg(l.on_accent.opacity(0.18)))
                        .child(short(&n.host)),
                )
            })
            .child(
                self.hover_button(("under", at), "plus", front)
                    .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        // A double click makes one all the same.
                        if e.click_count() < 2 {
                            this.send(under.clone(), window, cx);
                            this.write_on(window, cx);
                        }
                    })),
            )
            .when(n.forked, |e| {
                e.child(
                    div()
                        .flex_none()
                        .text_size(px(11.5))
                        .text_color(if front { l.on_accent } else { l.faint })
                        .child("fork"),
                )
            })
            .into_any_element()
    }

    fn can_move(&self) -> bool {
        self.store.with_state(Desk::can_move)
    }

    /// How strong something shows that is at work, which comes and goes.
    pub(super) fn pulse(&self) -> f32 {
        let now = self.store.with_state(|d| d.in_view().chat.now);
        let phase = (now / 100 % 12) as f32 / 12.;
        0.65 + 0.35 * (phase * std::f32::consts::TAU).cos()
    }
}

/// Its user is through with a review, or isn't after all.
pub(super) fn dealt(session: &str, id: u64, on: bool) -> Action {
    Action::Change {
        session: session.to_owned(),
        change: cheaphand_protocol::AboutChange::Dealt { id, on },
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
