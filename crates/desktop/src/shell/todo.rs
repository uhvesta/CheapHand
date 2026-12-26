//! The todo tree, on a page of its own and over the sessions, and what its pages share.

use std::rc::Rc;

use cheaphand_protocol::{Item, ItemChange, NewItem};
use cheaphand_view::todo::{Mark, Row, TodoAsk, title_of};
use gpui::base::Scrollbar;
use gpui::base::input::{InputEvent, InputState, TextareaState};
use gpui::base::text::TextViewState;
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, ElementId, Entity, FocusHandle, Focusable, FontWeight, Hsla,
    KeyDownEvent, SharedString, Subscription, UniformListScrollHandle, Window, div, px, relative,
    uniform_list,
};

use super::reach::Reach as _;
use super::side::{ROW, SIDE};
use super::{Shell, icon};
use crate::desk::{Action, Desk};
use crate::look::Look;
use crate::todo::{Deed, Key, Line, LinesOf, Sheet, Shift, Wants};
use crate::tree::Row as TreeRow;

/// How high a line of the page is, and how far in each one stands under its own.
const LINE: f32 = 34.;
const STEP: f32 = 24.;

/// The boxes of the pages, and what they were last filled for.
pub(super) struct Boxes {
    pub title: Entity<InputState>,
    pub outcome: Entity<TextareaState>,
    pub reply: Entity<TextareaState>,
    pub want_title: Entity<InputState>,
    pub want_outcome: Entity<TextareaState>,
    /// The item whose words they have, and what the message box is for beside it.
    of: (u64, &'static str),
    entry: Option<Key>,
    edits: Option<(u64, usize)>,
    sheet: Option<Sheet>,
    /// The words of the entry that is in view, laid out.
    pub said: Option<(String, Entity<TextViewState>)>,
    /// What has the keys on a page that has no box in use.
    pub focus: FocusHandle,
    list: UniformListScrollHandle,
    left: UniformListScrollHandle,
    pub scroll: gpui::ScrollHandle,
    rows: Rc<Vec<Row>>,
    rows_of: u64,
    /// Those at the left, with what belongs to the items under them.
    lines: Rc<Vec<Line>>,
    lines_of: Option<LinesOf>,
    _subscriptions: Vec<Subscription>,
}

/// An item on its way to another place in the tree.
struct Dragged {
    id: u64,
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

/// What a button of the mouse does.
type Press = Box<dyn Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App)>;

impl Boxes {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let line = |hint: &'static str, window: &mut Window, cx: &mut Context<Shell>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let text = |hint: &'static str, window: &mut Window, cx: &mut Context<Shell>| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, 14)
                    .placeholder(hint)
            })
        };
        let title = line(cheaphand_view::todo::UNNAMED, window, cx);
        let outcome = text("What is true once it is done", window, cx);
        let want_title = line("Its title", window, cx);
        let want_outcome = text("Done when", window, cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &title,
                window,
                |this, _, e: &InputEvent, window, cx| match e {
                    InputEvent::Change => this.item_written(false, window, cx),
                    InputEvent::PressEnter { .. } => {
                        let next = this.plan.outcome.read(cx).focus_handle(cx);
                        next.focus(window, cx);
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(&outcome, window, |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::Change) {
                    this.item_written(true, window, cx);
                }
            }),
            cx.subscribe_in(
                &want_title,
                window,
                |this, _, e: &InputEvent, window, cx| match e {
                    InputEvent::Change => this.want_written(window, cx),
                    InputEvent::PressEnter { .. } => this.deed(Deed::Edit(None), window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &want_outcome,
                window,
                |this, _, e: &InputEvent, window, cx| {
                    if matches!(e, InputEvent::Change) {
                        this.want_written(window, cx);
                    }
                },
            ),
        ];
        Self {
            title,
            outcome,
            reply: text("Your answer", window, cx),
            want_title,
            want_outcome,
            of: (0, ""),
            entry: None,
            edits: None,
            sheet: None,
            said: None,
            focus: cx.focus_handle().tab_stop(true),
            list: UniformListScrollHandle::new(),
            left: UniformListScrollHandle::new(),
            scroll: gpui::ScrollHandle::new(),
            rows: Rc::default(),
            rows_of: 0,
            lines: Rc::default(),
            lines_of: None,
            _subscriptions: subscriptions,
        }
    }

    /// The boxes with one line, and those with more.
    pub fn has_keys(&self, window: &Window, cx: &gpui::App) -> bool {
        let lines = [&self.title, &self.want_title].map(|b| b.read(cx).focus_handle(cx));
        let texts = [&self.outcome, &self.want_outcome, &self.reply];
        let texts = texts.map(|b| b.read(cx).focus_handle(cx));
        lines.iter().chain(&texts).any(|f| f.is_focused(window))
    }
}

/// The color of a mark's word.
pub(super) const fn color_of_mark(m: Mark, l: &Look) -> Hsla {
    match m {
        Mark::Draft | Mark::Ready => l.quiet,
        Mark::Working => l.accent,
        Mark::NeedsYou => l.warn,
        Mark::Done => l.good,
        Mark::Dropped => l.faint,
    }
}

/// The sign before an item, in the color `on` where the line is picked.
pub(super) fn mark(m: Mark, on: Option<Hsla>, l: &Look) -> gpui::Div {
    let color = on.unwrap_or(match m {
        Mark::Ready => l.faint,
        m => color_of_mark(m, l),
    });
    let ink = match (on, l.dark) {
        (Some(_), _) => l.picked,
        (None, true) => l.ground,
        (None, false) => l.on_accent,
    };
    let ring = div()
        .size(px(16.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full();
    let dot = |size: f32| div().size(px(size)).rounded_full().bg(color);
    let thin = |e: gpui::Div| e.border(px(1.5)).border_color(color);
    match m {
        Mark::Draft => ring.child(dot(6.)),
        Mark::Ready => thin(ring),
        Mark::Working => thin(ring).child(dot(8.)),
        Mark::NeedsYou => ring
            .bg(color)
            .text_size(px(11.))
            .line_height(px(16.))
            .font_weight(FontWeight::BOLD)
            .text_color(ink)
            .child("?"),
        Mark::Done => ring.bg(color).child(icon("check", 11.).text_color(ink)),
        Mark::Dropped => ring
            .border_1()
            .border_color(on.unwrap_or(l.line))
            .child(icon("x", 9.).text_color(color)),
    }
}

/// The word beside a draft.
pub(super) fn chip(text: &'static str, color: Hsla, line: Hsla) -> gpui::Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded(px(5.))
        .border_1()
        .border_color(line)
        .text_size(px(11.5))
        .line_height(px(18.))
        .text_color(color)
        .child(text)
}

impl Shell {
    /// The item that is chosen in the tree, and how many lines that has, for a test.
    #[doc(hidden)]
    pub fn item_at(&self) -> (u64, usize) {
        let at = self.store.with_state(|d| d.plan.tree.at);
        (at, self.plan.rows.len())
    }

    pub(super) fn deed(&mut self, it: Deed, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Action::Todo(it), window, cx);
    }

    /// A button with a word, which stands out if it is what is wanted most often.
    pub(super) fn deed_button(
        &self,
        id: impl Into<ElementId>,
        word: impl Into<SharedString>,
        main: bool,
        it: Deed,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.push(id, word, main)
            .on_click(self.sends(move || Action::Todo(it.clone()), cx))
    }

    /// The same without what it does.
    pub(super) fn push(
        &self,
        id: impl Into<ElementId>,
        word: impl Into<SharedString>,
        main: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        div()
            .id(id)
            .h(px(28.))
            .px(px(12.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(7.))
            .border_1()
            .text_size(px(13.))
            .cursor_pointer()
            .when(main, |e| {
                e.bg(l.accent)
                    .border_color(l.accent)
                    .text_color(l.on_accent)
                    .hover(|s| s.opacity(0.9))
                    .reach_on(l.on_accent)
            })
            .when(!main, |e| {
                e.border_color(l.line)
                    .text_color(l.text)
                    .hover(move |s| s.bg(l.hover))
                    .reach(&l)
            })
            .child(word.into())
    }

    /// A quiet word in the color of links.
    pub(super) fn deed_link(
        &self,
        id: impl Into<ElementId>,
        word: impl Into<SharedString>,
        it: Deed,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        div()
            .id(id)
            .text_color(l.accent)
            .cursor_pointer()
            .hover(gpui::Styled::underline)
            .on_click(self.sends(move || Action::Todo(it.clone()), cx))
            .reach(&l)
            .child(word.into())
    }

    /// The same with a picture before it.
    pub(super) fn icon_link(
        &self,
        id: &'static str,
        picture: &'static str,
        word: &'static str,
        it: Deed,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let l = self.look;
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .text_size(px(13.))
            .text_color(l.accent)
            .cursor_pointer()
            .hover(gpui::Styled::underline)
            .on_click(self.sends(move || Action::Todo(it.clone()), cx))
            .reach(&l)
            .child(icon(picture, 13.).text_color(l.accent))
            .child(word)
    }

    fn item_written(&mut self, outcome: bool, window: &mut Window, cx: &mut Context<Self>) {
        let b = &self.plan;
        let text = if outcome {
            b.outcome.read(cx).value()
        } else {
            b.title.read(cx).value()
        };
        let text = text.to_string();
        let id = self.plan.of.0;
        // It may have been filled, and not written in.
        let known = self.store.with_state(|d| {
            let i = d.plan.item(id);
            i.is_none_or(|i| *(if outcome { &i.outcome } else { &i.title }) == text)
        });
        if !known {
            self.deed(Deed::Write { id, outcome, text }, window, cx);
        }
    }

    fn want_written(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.plan.want_title.read(cx).value().to_string();
        let outcome = self.plan.want_outcome.read(cx).value().to_string();
        if self.plan.edits.is_some() {
            self.deed(Deed::Word { title, outcome }, window, cx);
        }
    }

    /// Fills the boxes when what is in them came from elsewhere, and gives the keys to a page that
    /// opens.
    pub(super) fn mind_plan(&mut self, d: &Desk, window: &mut Window, cx: &mut Context<Self>) {
        let p = &d.plan;
        if self.plan.rows_of != p.rev {
            self.plan.rows_of = p.rev;
            self.plan.rows = Rc::new(p.tree.rows());
        }
        let of = (d.drafts.tree && p.tree.is_used()).then(|| d.lines_of());
        if self.plan.lines_of != of {
            let lines = of.as_ref().map(|of| d.todo_lines(&self.plan.rows, of));
            self.plan.lines = Rc::new(lines.unwrap_or_default());
            self.plan.lines_of = of;
        }
        let t = d.in_view();
        let hint = match (t.item, t.planned, p.wants.is_some()) {
            (0, ..) => "Ask for something, or / for commands",
            (_, true, false) => "Ask, or say what you're after",
            (_, true, true) => "Say what to change, or edit the list",
            (_, false, _) => "Steer this item",
        };
        self.mind_words(p.item(t.item), hint, window, cx);
        self.mind_want(p.wants.as_ref(), window, cx);
        let entry = p.chosen().map(|c| Key::of(c.1));
        if self.plan.entry != entry {
            self.plan.entry = entry;
            self.plan.scroll.set_offset(gpui::point(px(0.), px(0.)));
            let hint = p.chosen().map_or("", |c| super::inbox::hint(c.1));
            self.plan.reply.update(cx, |b, cx| {
                b.set_value("", window, cx);
                b.set_placeholder(hint, window, cx);
            });
        }
        if self.plan.sheet != p.sheet {
            self.plan.sheet = p.sheet;
            self.plan.scroll.set_offset(gpui::point(px(0.), px(0.)));
            if d.palette.is_none() && d.settings.is_none() && d.archive.is_none() {
                match p.sheet {
                    Some(_) => self.plan.focus.focus(window, cx),
                    None => self.message.read(cx).focus_handle(cx).focus(window, cx),
                }
            }
        }
        let at = self.plan.rows.iter().position(|r| r.id == p.tree.at);
        if let Some(at) = at.filter(|_| self.plan.focus.is_focused(window)) {
            self.plan
                .list
                .scroll_to_item(at, gpui::ScrollStrategy::Nearest);
        }
    }

    fn mind_words(
        &mut self,
        i: Option<&Item>,
        hint: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let of = (i.map_or(0, |i| i.id), hint);
        if self.plan.of != of {
            if self.plan.of.0 != of.0 {
                self.plan.scroll.set_offset(gpui::point(px(0.), px(0.)));
            }
            self.plan.of = of;
            self.message
                .update(cx, |m, cx| m.set_placeholder(hint, window, cx));
        }
        let Some(i) = i else { return };
        if self.plan.title.read(cx).value() != i.title {
            let text = i.title.clone();
            self.plan
                .title
                .update(cx, |b, cx| b.set_value(text, window, cx));
        }
        if self.plan.outcome.read(cx).value() != i.outcome {
            let text = i.outcome.clone();
            self.plan
                .outcome
                .update(cx, |b, cx| b.set_value(text, window, cx));
        }
    }

    fn mind_want(&mut self, w: Option<&Wants>, window: &mut Window, cx: &mut Context<Self>) {
        let now = w.and_then(|w| Some((w.of, w.edits?)));
        if self.plan.edits == now {
            return;
        }
        // Filling them is no writing.
        self.plan.edits = None;
        let one = w.zip(now).and_then(|(w, at)| w.all.get(at.1));
        if let Some(one) = one {
            let (title, outcome) = (one.title.clone(), one.outcome.clone());
            self.plan
                .want_title
                .update(cx, |b, cx| b.set_value(title, window, cx));
            self.plan
                .want_outcome
                .update(cx, |b, cx| b.set_value(outcome, window, cx));
            let title = self.plan.want_title.read(cx).focus_handle(cx);
            title.focus(window, cx);
        } else if self.plan.has_keys(window, cx) {
            self.write_on(window, cx);
        }
        self.plan.edits = now;
    }

    // ------------------------------------------------------------ over the sessions

    /// The lines of the inbox and the tree over the sessions, as long as there is something in
    /// them.
    pub(super) fn todo_lines(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let (waits, used, sheet, item, open) = self.store.with_state(|d| {
            let t = &d.plan.tree;
            let shows = |s| d.plan.sheet == Some(s) && d.settings.is_none();
            let item = d.item_in_view();
            let item = d.plan.sheet.is_none() && d.archive.is_none() && item != 0;
            (
                t.todo.inbox.len(),
                t.is_used(),
                (shows(Sheet::Tree), shows(Sheet::Inbox)),
                item,
                d.drafts.tree,
            )
        });
        if waits == 0 && !used {
            return None;
        }
        let line = |id: &'static str, name: &'static str, on: bool, it: Deed| {
            let color = if on { l.on_accent } else { l.quiet };
            div()
                .id(id)
                .h(px(ROW))
                .px_2()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .when(on, |e| e.bg(l.picked).text_color(l.on_accent))
                .when(!on, |e| e.hover(move |s| s.bg(l.hover)))
                .on_click(self.sends(move || Action::Todo(it.clone()), cx))
                .reach_on(if on { l.on_accent } else { l.accent })
                .child(icon(id, 15.).text_color(color))
                .child(div().flex_1().child(name))
        };
        let count = div()
            .text_size(px(12.))
            .text_color(if sheet.1 { l.on_accent } else { l.faint })
            .child(waits.to_string());
        let inbox = (waits > 0).then(|| line("inbox", "Inbox", sheet.1, Deed::Inbox).child(count));
        // The line of the item that is in view has it, where the tree is unfolded.
        let on = sheet.0 || item && !open;
        let todo = used.then(|| {
            let arrow = self.arrow(open);
            line("todo", "Todo", on, Deed::Tree).child(
                div()
                    .id("todo-left")
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .hover(move |s| s.bg(if on { l.accent } else { l.line }))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.deed(Deed::Left, window, cx);
                    }))
                    .reach_on(if on { l.on_accent } else { l.accent })
                    .child(arrow.when(on, |e| e.text_color(l.on_accent))),
            )
        });
        let tree = (used && open).then(|| self.left_tree(cx));
        Some(
            div()
                .px_2()
                .pb_2()
                // Room for the sessions stays below it.
                .max_h(relative(0.6))
                .min_h_0()
                .flex()
                .flex_col()
                .children(inbox)
                .children(todo)
                .children(tree)
                .into_any_element(),
        )
    }

    fn left_tree(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let n = self.plan.lines.len();
        let rows = uniform_list(
            "todo-lines",
            n,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let lines = this.plan.lines.clone();
                range
                    .map(|i| match &lines[i] {
                        Line::Item { row, front, inside } => {
                            this.left_line(row, *front, *inside, cx)
                        }
                        Line::Sub(s) => {
                            // It stands where an item in this one does.
                            let line = this.side_line("todo-sub", i);
                            let line = line.pl(px(26. + 14. * s.depth as f32));
                            this.sub(line, i, &TreeRow::Sub(s.clone()), s, cx)
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.plan.left)
        .size_full();
        div()
            .relative()
            .h(px(ROW * n as f32))
            .child(rows)
            .child(Scrollbar::vertical(&self.plan.left).id("todo-lines-bar"))
    }

    /// The lines at the left, each with whether it is in view and what goes there.
    pub(super) fn left_stops(&self) -> impl Iterator<Item = (bool, Action)> {
        self.plan.lines.iter().map(|l| (l.is_front(), l.go()))
    }

    fn left_line(&self, r: &Row, front: bool, inside: bool, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        // While something of it shows, that has the color.
        let on = front && !inside;
        let (id, open) = (r.id, r.open);
        let color = if on {
            l.on_accent
        } else if matches!(r.mark, Mark::Done | Mark::Dropped | Mark::Draft) {
            l.faint
        } else {
            l.text
        };
        div()
            .id(ElementId::from(("todo-line", id)))
            .h(px(ROW))
            .w_full()
            .pl(px(8. + 14. * r.deep as f32))
            .pr_2()
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .text_size(px(13.))
            .text_color(color)
            .cursor_pointer()
            .when(on, |e| e.bg(l.picked))
            .when(inside, |e| e.bg(l.line))
            .when(!on, |e| e.hover(move |s| s.bg(l.hover)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let go = if inside {
                    Action::Alone
                } else {
                    Action::Todo(Deed::Open(id))
                };
                this.send(go, window, cx);
                this.write_on(window, cx);
            }))
            .on_mouse_down(gpui::MouseButton::Right, self.item_menu(id, cx))
            .child(self.item_arrow(("left-fold", id), id, open, on, cx))
            .child(mark(r.mark, on.then_some(l.on_accent), &l))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(r.mark == Mark::Dropped, gpui::Styled::line_through)
                    .child(SharedString::from(r.title.clone())),
            )
            .into_any_element()
    }

    fn item_menu(&self, id: u64, cx: &Context<Self>) -> Press {
        Box::new(cx.listener(move |this, _, window, cx| {
            // Or the line would have the keys, and not the box that this opens.
            window.prevent_default();
            this.deed(Deed::Menu(id, ""), window, cx);
        }))
    }

    /// Folds what is under an item, or keeps the room for that.
    fn item_arrow(
        &self,
        name: (&'static str, u64),
        id: u64,
        open: Option<bool>,
        on: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let l = self.look;
        div()
            .id(ElementId::from(name))
            .size(px(12.))
            .flex_none()
            .children(open.map(|open| self.arrow(open).when(on, |e| e.text_color(l.on_accent))))
            .when_some(open, |e, open| {
                e.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.deed(Deed::Fold { id, folded: open }, window, cx);
                }))
            })
    }

    // ------------------------------------------------------------ on its own page

    /// The page that lies over the conversation, if one does.
    pub(super) fn sheet(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let it = match self.store.with_state(|d| d.plan.sheet)? {
            Sheet::Tree => self.tree_page(cx),
            Sheet::Inbox => self.inbox(window, cx),
        };
        let page = div()
            .id("sheet")
            .key_context("Todo")
            .track_focus(&self.plan.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if this.plan.focus.is_focused(window) && this.sheet_key(e, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(it);
        Some(page.into_any_element())
    }

    fn sheet_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        if m.control || m.platform || m.shift {
            return false;
        }
        if self.store.with_state(|d| d.plan.sheet) == Some(Sheet::Inbox) {
            return !m.alt && self.inbox_key(key, window, cx);
        }
        let (id, row) = self.store.with_state(|d| {
            let id = d.plan.tree.at;
            (id, self.plan.rows.iter().find(|r| r.id == id).cloned())
        });
        let change = |change| Deed::Ask(TodoAsk::Change { id, change });
        let it = match (key, m.alt) {
            ("down" | "up", false) => Deed::Step { back: key == "up" },
            ("a", false) => Deed::Ask(TodoAsk::Add(self.beside_item(id))),
            _ if id == 0 => return false,
            ("up", true) => Deed::Shift(id, Shift::Up),
            ("down", true) => Deed::Shift(id, Shift::Down),
            ("right", true) => Deed::Shift(id, Shift::In),
            ("left", true) => Deed::Shift(id, Shift::Out),
            (_, true) => return false,
            ("right", _) => match row.and_then(|r| r.open) {
                Some(false) => Deed::Fold { id, folded: false },
                _ => Deed::Step { back: false },
            },
            ("left", _) => match row.and_then(|r| r.open) {
                Some(true) => Deed::Fold { id, folded: true },
                _ => {
                    let up = |d: &Desk| d.plan.item(id).map_or(0, |i| i.parent);
                    match self.store.with_state(up) {
                        0 => return true,
                        up => Deed::Choose(up),
                    }
                }
            },
            ("enter", _) => Deed::Open(id),
            ("space" | "menu", _) => Deed::Menu(id, ""),
            ("r", _) => change(ItemChange::Ready { under: false }),
            ("d", _) => change(ItemChange::Draft),
            ("x", _) => change(ItemChange::Drop),
            ("n", _) => Deed::Ask(TodoAsk::Add(NewItem {
                parent: id,
                ..NewItem::default()
            })),
            // The box asks before it goes for good.
            ("delete" | "backspace", _) => Deed::Menu(id, "Delete"),
            _ => return false,
        };
        self.deed(it, window, cx);
        true
    }

    /// A new item right behind this one.
    fn beside_item(&self, id: u64) -> NewItem {
        self.store.with_state(|d| {
            let todo = &d.plan.tree.todo;
            let parent = todo.item(id).map_or(0, |i| i.parent);
            let mut after = todo.under(parent).skip_while(|i| i.id != id).skip(1);
            NewItem {
                parent,
                before: after.next().map_or(0, |i| i.id),
                ..NewItem::default()
            }
        })
    }

    fn tree_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let n = self.plan.rows.len();
        if n == 0 {
            return self.no_items(cx);
        }
        let rows = uniform_list(
            "items",
            n,
            cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                let rows = this.plan.rows.clone();
                let keys = this.plan.focus.is_focused(window);
                let keys = keys.then(|| this.store.with_state(|d| d.plan.tree.at));
                range
                    .map(|i| this.item_line(&rows[i], keys == Some(rows[i].id), cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.plan.list)
        .size_full()
        .px(px(12.));
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(self.tree_bar(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .pt(px(10.))
                    .pb(px(10.))
                    // What is let go of under the last one goes to the end.
                    .id("items-end")
                    .drag_over::<Dragged>(move |s, _, _, _| s.bg(l.accent.opacity(0.04)))
                    .on_drop(cx.listener(|this, d: &Dragged, window, cx| {
                        this.move_item(d, 0, 0, window, cx);
                    }))
                    .child(rows)
                    .child(Scrollbar::vertical(&self.plan.list).id("items-bar")),
            )
            .into_any_element()
    }

    /// What the page says while there is nothing in the tree.
    fn no_items(&self, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .px_6()
            .child(
                div()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("What should get done?"),
            )
            .child(
                div()
                    .text_color(l.quiet)
                    .child("Each item says when it is done. Agents work through what is ready."),
            )
            .child(
                self.deed_button(
                    "first-item",
                    "New todo item",
                    true,
                    Deed::Ask(TodoAsk::Add(NewItem::default())),
                    cx,
                )
                .mt_3(),
            )
            .into_any_element()
    }

    fn tree_bar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        self.store.with_state(|d| {
            let t = &d.plan.tree.todo;
            let (works, needs) = (t.working(), t.needing_you());
            let run = t.run;
            let word = if run { "Pause" } else { "Run" };
            let about = match () {
                () if !t.paused.is_empty() => Some((t.paused.clone(), l.warn)),
                () if !run && works + needs == 0 => {
                    let ready = t.items.iter().filter(|i| t.may_start(i.id)).count();
                    let text = match ready {
                        0 => "Nothing is ready yet".to_owned(),
                        n => format!("{n} ready"),
                    };
                    Some((text, l.faint))
                }
                () => None,
            };
            let step =
                |id: &'static str, name: &'static str, to: Option<u64>| {
                    div()
                        .id(id)
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .text_color(if to.is_some() { l.text } else { l.line })
                        .when_some(to, |e, to| {
                            e.cursor_pointer()
                                .hover(move |s| s.bg(l.hover))
                                .on_click(self.sends(
                                    move || Action::Todo(Deed::Ask(TodoAsk::AtOnce(to))),
                                    cx,
                                ))
                                .reach(&l)
                        })
                        .child(name)
                };
            let n = t.at_once.max(1);
            div()
                .min_h(px(48.))
                .px(px(24.))
                .py(px(8.))
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap_x_3()
                .gap_y_1()
                .border_b_1()
                .border_color(l.line)
                .text_size(px(13.))
                .child(self.deed_button("run", word, !run, Deed::Run(!run), cx))
                .when(works > 0, |e| {
                    let text = format!("{works} working");
                    e.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_color(l.accent)
                            .child(super::side::dot(Some(l.accent), 8.))
                            .child(text),
                    )
                })
                .when(needs > 0, |e| {
                    let s = if needs == 1 { "s" } else { "" };
                    let text = format!("{needs} need{s} you");
                    e.child(
                        self.deed_link("needs-you", text, Deed::Inbox, cx)
                            .text_color(l.warn),
                    )
                })
                .children(
                    about.map(|(text, color)| {
                        div().min_w_0().truncate().text_color(color).child(text)
                    }),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_color(l.faint).child("At once"))
                        .child(
                            div()
                                .h(px(28.))
                                .px(px(2.))
                                .flex()
                                .items_center()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(l.line)
                                .child(step("fewer", "−", (n > 1).then(|| n - 1)))
                                .child(div().w(px(20.)).text_center().child(n.to_string()))
                                .child(step("more-at-once", "+", Some(n + 1))),
                        ),
                )
                .child(self.icon_link(
                    "add-item",
                    "plus",
                    "Add",
                    Deed::Ask(TodoAsk::Add(NewItem::default())),
                    cx,
                ))
        })
    }

    fn move_item(
        &mut self,
        d: &Dragged,
        parent: u64,
        before: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let under = self
            .store
            .with_state(|s| s.plan.tree.todo.family(d.id).contains(&parent));
        if d.id != before && !(under && parent != 0) {
            let (id, change) = (d.id, ItemChange::Move { parent, before });
            self.deed(Deed::Ask(TodoAsk::Change { id, change }), window, cx);
        }
    }

    fn item_line(&self, r: &Row, keys: bool, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let id = r.id;
        let parent = self
            .store
            .with_state(|d| d.plan.item(id).map_or(0, |i| i.parent));
        let quiet = matches!(r.mark, Mark::Done | Mark::Dropped);
        let word = match r.mark {
            Mark::Draft | Mark::Ready => None,
            m => Some((m.word(), color_of_mark(m, &l))),
        };
        let taken = Dragged {
            id,
            title: r.title.clone(),
        };
        let inside = STEP.mul_add(r.deep as f32, 8.);
        let from = r.mark == Mark::Draft && r.says.starts_with("from ");
        div()
            .id(SharedString::from(format!("item-{id}")))
            .relative()
            .group("item")
            .h(px(LINE))
            .w_full()
            .pl(px(inside))
            .pr(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(7.))
            .cursor_pointer()
            .border_1()
            .border_color(gpui::transparent_black())
            .when(keys, |e| e.bg(l.accent.opacity(0.1)).border_color(l.accent))
            .when(!keys, |e| e.hover(move |s| s.bg(l.raised)))
            .on_click(self.sends(move || Action::Todo(Deed::Open(id)), cx))
            .on_mouse_down(gpui::MouseButton::Right, self.item_menu(id, cx))
            .on_drag(taken, move |d, _, _, cx| {
                cx.new(|_| Carried(d.title.clone(), l))
            })
            .drag_over::<Dragged>(move |s, _, _, _| s.bg(l.accent.opacity(0.18)))
            .on_drop(cx.listener(move |this, d: &Dragged, window, cx| {
                if d.id != id {
                    this.move_item(d, id, 0, window, cx);
                }
            }))
            .child(self.item_arrow(("fold", id), id, r.open, false, cx))
            .child(mark(r.mark, None, &l))
            .child(
                div()
                    .min_w(px(60.))
                    .truncate()
                    .when(quiet, |e| e.text_color(l.faint))
                    .when(r.mark == Mark::Draft, |e| e.text_color(l.quiet))
                    .when(r.mark == Mark::Dropped, gpui::Styled::line_through)
                    .child(SharedString::from(r.title.clone())),
            )
            .when(r.mark == Mark::Draft, |e| {
                e.child(chip("Draft", l.quiet, l.line))
            })
            .child(div().flex_1())
            .when(from, |e| e.child(icon("bot", 13.).text_color(l.faint)))
            .when(!r.says.is_empty(), |e| {
                e.child(
                    div()
                        // What is short is worth more than the end of a long title.
                        .map(|e| {
                            if r.says.len() < 24 {
                                e.flex_none()
                            } else {
                                e.min_w_0()
                            }
                        })
                        .max_w(gpui::relative(0.45))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(l.faint)
                        .child(SharedString::from(r.says.clone())),
                )
            })
            .when(r.next, |e| {
                e.child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .rounded(px(5.))
                        .bg(l.field)
                        .text_size(px(11.5))
                        .line_height(px(20.))
                        .text_color(l.quiet)
                        .child("Next"),
                )
            })
            .when(r.mark == Mark::Working, |e| {
                e.child(
                    div()
                        .id(ElementId::from(("stop", id)))
                        .h(px(24.))
                        .px(px(10.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(l.line)
                        .bg(l.ground)
                        .text_size(px(12.))
                        .hover(move |s| s.bg(l.hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.deed(Deed::Ask(TodoAsk::Stop { id }), window, cx);
                        }))
                        .child("Stop"),
                )
            })
            .children(word.map(|(word, color)| {
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .text_color(color)
                    .child(word)
            }))
            .child(self.line_buttons(id, cx))
            // What is let go of at its upper edge goes before it, and not into it.
            .children(cx.has_active_drag().then(|| {
                div()
                    .id(ElementId::from(("before", id)))
                    .absolute()
                    .occlude()
                    .top(px(-4.))
                    .left(px(inside))
                    .right_0()
                    .h(px(11.))
                    .drag_over::<Dragged>(move |s, _, _, _| s.border_t_2().border_color(l.accent))
                    .on_drop(cx.listener(move |this, d: &Dragged, window, cx| {
                        cx.stop_propagation();
                        this.move_item(d, parent, id, window, cx);
                    }))
            }))
            .into_any_element()
    }

    /// What shows at the end of a line while the mouse is there.
    fn line_buttons(&self, id: u64, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let button = |name: &'static str, it: Deed| {
            div()
                .id(ElementId::from((name, id)))
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .hover(move |s| s.bg(l.line))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.deed(it.clone(), window, cx);
                }))
                .child(icon(name, 14.).text_color(l.quiet))
        };
        let new = NewItem {
            parent: id,
            ..NewItem::default()
        };
        div()
            .absolute()
            .right(px(6.))
            .flex()
            .pl_2()
            .bg(l.raised)
            .rounded(px(6.))
            .invisible()
            .group_hover("item", |s| s.visible())
            .child(button("plus", Deed::Ask(TodoAsk::Add(new))))
            .child(button("more", Deed::Menu(id, "")))
    }

    /// The items above one, each of which a click goes to.
    pub(super) fn crumbs(&self, d: &Desk, id: u64, cx: &Context<Self>) -> Vec<AnyElement> {
        let l = self.look;
        let mut above = d.plan.tree.todo.above(id);
        above.reverse();
        let all = above.into_iter().map(|i| (title_of(i), Deed::Open(i.id)));
        let all = std::iter::once(("Todo", Deed::Tree)).chain(all);
        let mut out = Vec::new();
        for (i, (name, it)) in all.enumerate() {
            if i > 0 {
                out.push(
                    icon("chevron-right", 9.)
                        .text_color(l.faint)
                        .into_any_element(),
                );
            }
            out.push(
                self.deed_link(("crumb", i), name.to_owned(), it, cx)
                    .min_w(px(24.))
                    .max_w(px(200.))
                    .truncate()
                    .text_color(l.faint)
                    .into_any_element(),
            );
        }
        out
    }
}
