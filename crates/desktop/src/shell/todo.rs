//! The todo tree: the page with all of it, an item beside its chat, what waits for the person, and
//! the items that an agent proposes.

use std::rc::Rc;

use cheaphand_protocol::{
    AskKind, Attachment, AttachmentKind, Mark, Progress, TodoChange, TodoItem, TodoTree,
};
use cheaphand_text::plural;
use gpui::base::input::{InputEvent, InputState, TextareaState};
use gpui::base::{Input, ObservedElement, Scrollbar, TestSupportExt as _, Textarea};
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Hsla,
    Keystroke, SharedString, Stateful, Subscription, UniformListScrollHandle, Window, div, px,
    uniform_list,
};

use super::reach::Reach as _;
use super::side::dot;
use super::{Shell, icon};
use crate::aside::Purpose;
use crate::desk::{Action, Desk};
use crate::look::Look;
use crate::todo::{Form, Line, Plan, Planned, Planning, Shows, Step, Todoing};
use crate::tree::Todos;

const ROW: f32 = 36.;
/// How wide the words of an item are beside its chat.
const WORDS: f32 = 400.;
const PLAN: f32 = 460.;

/// Which words the boxes hold.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Filled {
    Form(u64, u64),
    Plan(String, usize),
}

/// What the window keeps for the tree itself.
pub(super) struct Held {
    pub keys: FocusHandle,
    list: UniformListScrollHandle,
    title: Entity<InputState>,
    done: Entity<TextareaState>,
    say: Entity<InputState>,
    filled: Option<Filled>,
    writes: Option<u64>,
    /// What was in view, and where the keys were.
    shown: Option<Shows>,
    at: u64,
}

impl Held {
    pub fn new(
        window: &mut Window,
        subscriptions: &mut Vec<Subscription>,
        cx: &mut Context<Shell>,
    ) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("What is to be done"));
        let done = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder("Done when… An agent begins nothing that doesn't say")
        });
        let say = cx.new(|cx| InputState::new(window, cx));
        subscriptions.push(cx.subscribe_in(&title, window, |this, _, e, window, cx| {
            if let InputEvent::PressEnter { secondary, .. } = e {
                this.save_form(!secondary, window, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&done, window, |this, _, e, window, cx| {
            if matches!(
                e,
                InputEvent::PressEnter {
                    secondary: true,
                    ..
                }
            ) {
                this.save_form(false, window, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&say, window, |this, _, e, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.say_it(window, cx);
            }
        }));
        Self {
            keys: cx.focus_handle(),
            list: UniformListScrollHandle::new(),
            title,
            done,
            say,
            filled: None,
            writes: None,
            shown: None,
            at: 0,
        }
    }
}

/// What stands around the conversation, or in its place.
#[derive(Default)]
pub(super) struct Sides {
    /// The words of the item that it is the chat of.
    pub item: Option<AnyElement>,
    /// What an agent proposes, and whether that is the one of the chat beside it.
    pub plan: Option<(AnyElement, bool)>,
}

/// What the bar at the top says of what is in view.
pub(super) fn title(d: &Desk) -> Option<(String, String)> {
    let tree = &d.todo.tree;
    Some(match d.todo.shows {
        Some(Shows::Tree) => (
            "Todo".to_owned(),
            "Your plan. Agents work through what is ready.".to_owned(),
        ),
        Some(Shows::Needs) => (
            "Needs you".to_owned(),
            "What the agents of the todo tree wait for".to_owned(),
        ),
        _ => {
            let i = d.item_in_view()?;
            let mut over: Vec<&str> = tree.above(i.id).map(|a| a.title.as_str()).collect();
            over.push("Todo");
            over.reverse();
            (cheaphand_text::one_line(&i.title), over.join(" › "))
        }
    })
}

/// The name of one of many.
fn named(name: &str, n: impl std::fmt::Display) -> SharedString {
    format!("{name}-{n}").into()
}

fn act(it: Todoing) -> Action {
    Action::Todo(it)
}

fn change(c: TodoChange) -> Action {
    act(Todoing::Change(c))
}

fn color_of(i: &TodoItem, l: &Look) -> Hsla {
    match i.progress {
        Progress::Working => l.accent,
        Progress::NeedsYou => l.warn,
        Progress::Done => l.good,
        _ => l.faint,
    }
}

/// How an item stands, as a round picture.
fn state(i: &TodoItem, on: Option<Hsla>, l: &Look) -> Div {
    let of = |c: Hsla| on.unwrap_or(c);
    let round = div()
        .size(px(15.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full();
    let ring = |c: Hsla| round.border(px(1.5)).border_color(c);
    let inner = |c: Hsla| div().size(px(7.)).rounded_full().bg(c);
    match (i.progress, i.mark) {
        (Progress::Working, _) => ring(of(l.accent)).child(inner(of(l.accent))),
        (Progress::NeedsYou, _) => {
            let round = div()
                .size(px(15.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full();
            round.bg(l.warn).child(
                div()
                    .text_size(px(10.5))
                    .line_height(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(l.on_accent)
                    .child("?"),
            )
        }
        (Progress::Blocked, _) => {
            ring(of(l.faint)).child(div().w(px(7.)).h(px(1.5)).bg(of(l.faint)))
        }
        (Progress::Done, _) => {
            let c = if on.is_some() { l.picked } else { l.on_accent };
            ring(of(l.good))
                .bg(of(l.good))
                .child(icon("check", 10.).text_color(c))
        }
        (Progress::Dropped, _) => ring(of(l.line)).child(icon("x", 9.).text_color(of(l.faint))),
        (Progress::Open, Mark::Incomplete) => ring(of(l.violet)).border_dashed(),
        (Progress::Open, Mark::Draft) => {
            ring(gpui::transparent_black()).child(inner(of(l.faint)).size(px(6.)))
        }
        (Progress::Open, Mark::Ready) => ring(of(l.faint)),
    }
}

/// The mark of an item in words, for one that isn't ready.
fn tag(mark: Mark, on: Option<Hsla>, l: &Look) -> Option<Div> {
    let c = match mark {
        Mark::Ready => return None,
        Mark::Draft => l.quiet,
        Mark::Incomplete => l.violet,
    };
    let c = on.unwrap_or(c);
    Some(
        div()
            .flex_none()
            .px(px(6.))
            .rounded(px(5.))
            .border_1()
            .border_color(c.opacity(0.45))
            .when(mark == Mark::Incomplete, gpui::Styled::border_dashed)
            .text_size(px(11.5))
            .line_height(px(17.))
            .text_color(c)
            .child(mark.label()),
    )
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
        let l = self.1;
        div()
            .px_2()
            .py_1()
            .max_w(px(320.))
            .truncate()
            .rounded(px(6.))
            .bg(l.raised)
            .border_1()
            .border_color(l.line)
            .text_size(px(13.))
            .text_color(l.text)
            .child(self.0.clone())
    }
}

fn heading(text: &'static str, l: &Look) -> Div {
    div()
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(l.faint)
        .child(text)
}

fn card(l: &Look) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(10.))
        .border_1()
        .border_color(l.line)
}

impl Shell {
    /// The item that the keys are at in the tree, for a test.
    #[doc(hidden)]
    pub fn todo_at(&self) -> String {
        let at = |d: &Desk| d.todo.tree.get(d.todo.at).map(|i| i.title.clone());
        self.store.with_state(at).unwrap_or_default()
    }

    // ------------------------------------------------------------ in step

    pub(super) fn mind_todo(&mut self, d: &Desk, window: &mut Window, cx: &mut Context<Self>) {
        let t = &d.todo;
        let edited = d.plan_in_view().and_then(|(s, p)| {
            let at = p.edits?;
            Some((Filled::Plan(s.to_owned(), at), p.items.get(at)?))
        });
        let (now, title, done) = match (&t.form, edited) {
            (Some(f), _) => (
                Some(Filled::Form(f.id, f.parent)),
                f.title.clone(),
                f.done_when.clone(),
            ),
            (None, Some((of, i))) => (Some(of), i.title.clone(), i.done_when.clone()),
            _ => (None, String::new(), String::new()),
        };
        if self.todo.filled != now {
            let opens = now.is_some();
            self.todo.filled = now;
            if opens {
                self.todo
                    .title
                    .update(cx, |s, cx| s.set_value(title, window, cx));
                self.todo
                    .done
                    .update(cx, |s, cx| s.set_value(done, window, cx));
                self.todo.title.read(cx).focus_handle(cx).focus(window, cx);
            } else {
                self.back_to_todo(d, window, cx);
            }
        }
        if self.todo.writes != t.writes {
            self.todo.writes = t.writes;
            if t.writes.is_some() {
                self.todo.say.update(cx, |s, cx| {
                    s.set_value("", window, cx);
                    s.set_placeholder("Write to its agent", window, cx);
                });
                self.todo.say.read(cx).focus_handle(cx).focus(window, cx);
            } else {
                self.back_to_todo(d, window, cx);
            }
        }
        if self.todo.shown != t.shows {
            self.todo.shown = t.shows;
            if self.todo.filled.is_none() && self.todo.writes.is_none() && d.palette.is_none() {
                self.back_to_todo(d, window, cx);
            }
            self.todo.at = 0;
        }
        if self.todo.at != t.at {
            self.todo.at = t.at;
            if let Some(at) = t.at_line() {
                self.todo
                    .list
                    .scroll_to_item(at, gpui::ScrollStrategy::Nearest);
            }
        }
    }

    /// The keys go to the tree, or to the message box where the conversation is in view.
    fn back_to_todo(&mut self, d: &Desk, window: &mut Window, cx: &mut Context<Self>) {
        if d.settings.is_some() || d.archive.is_some() {
            return;
        }
        if d.todo.shows.is_some() {
            self.todo.keys.focus(window, cx);
        } else {
            self.message.read(cx).focus_handle(cx).focus(window, cx);
        }
    }

    fn save_form(&mut self, more: bool, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.todo.title.read(cx).value().to_string();
        let done_when = self.todo.done.read(cx).value().to_string();
        let form = self.store.with_state(|d| d.todo.form.clone());
        if let Some(form) = form {
            let more = more && form.id == 0;
            if more {
                // What is written next begins with nothing.
                self.todo.filled = None;
            }
            let title = title.trim().to_owned();
            let done_when = done_when.trim().to_owned();
            let form = Form {
                title,
                done_when,
                ..form
            };
            self.send(act(Todoing::Save { form, more }), window, cx);
        } else if let Some(Filled::Plan(session, _)) = self.todo.filled.clone() {
            let words = Planning::Words { title, done_when };
            self.send(act(Todoing::Plan(session, words)), window, cx);
        }
    }

    fn say_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.todo.say.read(cx).value().to_string();
        if let Some(id) = self.todo.writes {
            self.send(act(Todoing::Say { id, text }), window, cx);
        }
    }

    /// Lets go of what is being written, and changes nothing.
    pub(super) fn leave_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let it = self.store.with_state(|d| {
            if d.todo.writes.is_some() {
                Todoing::Write(None)
            } else if d.todo.form.is_some() {
                Todoing::Form(None)
            } else {
                let session = d.plan_in_view().map(|p| p.0.to_owned());
                Todoing::Plan(session.unwrap_or_default(), Planning::Edit(None))
            }
        });
        self.send(act(it), window, cx);
    }

    /// From an item to the tree, and from there to the conversation.
    pub(super) fn leave_todo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let it = self.store.with_state(|d| match d.todo.shows {
            Some(Shows::Tree) | None => Todoing::Close,
            Some(_) => Todoing::Show(Shows::Tree),
        });
        self.send(act(it), window, cx);
        self.write_on(window, cx);
    }

    // ------------------------------------------------------------ keys

    /// A key that was pressed while the tree has them.
    pub(super) fn todo_key(
        &mut self,
        k: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (id, shows, item) = self.store.with_state(|d| {
            let shows = d.todo.shows;
            let id = match shows {
                Some(Shows::Item(id)) => id,
                _ => d.todo.at,
            };
            (id, shows, d.todo.tree.get(id).cloned())
        });
        let Some(shows) = shows else { return false };
        let m = k.modifiers;
        if m.control || m.platform || shows == Shows::Needs {
            return false;
        }
        let tree = shows == Shows::Tree;
        let step = |s| Some(Todoing::Step(s));
        let mark = |mark| {
            Some(Todoing::Change(TodoChange::Mark {
                id,
                mark,
                within: false,
            }))
        };
        let new = |parent| {
            Some(Todoing::Form(Some(Form {
                parent,
                ..Form::default()
            })))
        };
        let Some(item) = item else {
            // There is nothing yet, or nothing that the keys are at.
            let it = match k.key.as_str() {
                "n" => new(0),
                "up" | "down" => step(Step::First),
                _ => None,
            };
            let Some(it) = it else { return false };
            self.send(act(it), window, cx);
            return true;
        };
        let it = match k.key.as_str() {
            "up" | "down" if m.alt => Some(Todoing::Shift {
                id,
                back: k.key == "up",
            }),
            "up" if tree => step(Step::Up),
            "down" if tree => step(Step::Down),
            "home" if tree => step(Step::First),
            "end" if tree => step(Step::Last),
            "right" if tree => step(Step::In),
            "left" if tree => step(Step::Out),
            _ if m.alt => None,
            "enter" if tree => Some(Todoing::Open(id)),
            "enter" => Some(Todoing::Chat(id)),
            "space" | "menu" => Some(Todoing::Ask(Purpose::Item, id.to_string())),
            "n" if m.shift || !tree => new(id),
            "n" => new(item.parent),
            "e" | "f2" => Some(Todoing::Form(Some(Form::of(&item)))),
            "r" => mark(Mark::Ready),
            "d" => mark(Mark::Draft),
            "i" => mark(Mark::Incomplete),
            "m" => Some(Todoing::Ask(Purpose::ItemInto, id.to_string())),
            "l" => Some(Todoing::Ask(Purpose::ItemLink, id.to_string())),
            "delete" | "backspace" => Some(Todoing::Ask(Purpose::ItemGone, id.to_string())),
            _ => None,
        };
        let Some(it) = it else { return false };
        self.send(act(it), window, cx);
        cx.notify();
        true
    }

    // ------------------------------------------------------------ small parts

    fn todo_button(
        &self,
        id: impl Into<SharedString>,
        text: impl Into<SharedString>,
        first: bool,
        cx: &Context<Self>,
        action: impl Fn() -> Action + 'static,
    ) -> ObservedElement<Stateful<Div>> {
        let l = self.look;
        div()
            .id(id.into())
            .test_support()
            .h(px(30.))
            .px_3()
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(7.))
            .text_size(px(13.))
            .cursor_pointer()
            .when(first, |e| {
                e.bg(l.picked)
                    .text_color(l.on_accent)
                    .hover(|s| s.opacity(0.9))
                    .reach_on(l.on_accent)
            })
            .when(!first, |e| {
                e.border_1()
                    .border_color(l.line)
                    .hover(move |s| s.bg(l.hover))
                    .reach(&l)
            })
            .on_click(self.sends(action, cx))
            .child(text.into())
    }

    fn todo_link(
        &self,
        id: impl Into<SharedString>,
        name: &'static str,
        text: impl Into<SharedString>,
        cx: &Context<Self>,
        action: impl Fn() -> Action + 'static,
    ) -> ObservedElement<Stateful<Div>> {
        let l = self.look;
        div()
            .id(id.into())
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .rounded(px(5.))
            .text_size(px(13.))
            .text_color(l.accent)
            .cursor_pointer()
            .hover(|s| s.underline())
            .on_click(self.sends(action, cx))
            .reach(&l)
            .when(!name.is_empty(), |e| {
                e.child(icon(name, 13.).text_color(l.accent))
            })
            .child(text.into())
    }

    // ------------------------------------------------------------ among the sessions

    pub(super) fn todo_row(&self, line: Stateful<Div>, t: Todos, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let on = t.on;
        let c = |c: Hsla| if on { l.on_accent } else { c };
        line.pl(px(8.))
            .cursor_pointer()
            .when(on, |e| e.bg(l.picked).text_color(l.on_accent))
            .when(!on, |e| e.hover(move |s| s.bg(l.hover)))
            .on_click(self.sends(|| act(Todoing::Show(Shows::Tree)), cx))
            .child(
                div()
                    .size(px(14.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.5))
                    .border(px(1.5))
                    .border_color(c(l.quiet))
                    .child(icon("check", 9.).text_color(c(l.quiet))),
            )
            .child(div().flex_1().min_w_0().truncate().child("Todo"))
            .when(t.working > 0, |e| {
                let color = c(l.accent);
                e.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(12.))
                        .text_color(c(l.quiet))
                        .child(dot(Some(color), 7.))
                        .child(t.working.to_string()),
                )
            })
            .when(t.need > 0, |e| {
                e.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(12.))
                        .text_color(c(l.quiet))
                        .child(dot(Some(c(l.warn)), 7.))
                        .child(t.need.to_string()),
                )
            })
            .into_any_element()
    }

    // ------------------------------------------------------------ the page

    /// What of the tree is in view in place of the conversation.
    pub(super) fn todo_page(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.store.clone();
        let (shows, over) =
            store.with_state(|d| (d.todo.shows, d.settings.is_some() || d.archive.is_some()));
        let shows = shows.filter(|_| !over)?;
        let inner = match shows {
            Shows::Tree => self.todo_tree(cx),
            Shows::Needs => self.todo_needs(cx),
            Shows::Item(_) => self.todo_item(true, cx)?,
        };
        Some(
            div()
                .id("todo")
                .key_context("Todo")
                .track_focus(&self.todo.keys)
                .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                    if this.todo.keys.is_focused(window) && this.todo_key(&e.keystroke, window, cx)
                    {
                        cx.stop_propagation();
                    }
                }))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(inner)
                .into_any_element(),
        )
    }

    fn todo_tree(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let store = self.store.clone();
        let (tree, lines, form, up) = store.with_state(|d| {
            let t = &d.todo;
            (t.tree.clone(), t.lines.clone(), t.form.clone(), d.is_up(""))
        });
        let empty = lines.is_empty();
        let keys = "N adds one, Shift-N in it. Enter opens, Space shows all that can be done. R, D and I mark it. Alt-Up and Alt-Down move it.";
        let list = uniform_list(
            "todo-lines",
            lines.len(),
            cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                this.todo_lines(range, window, cx)
            }),
        )
        .track_scroll(&self.todo.list)
        .size_full()
        .px_4()
        .py_2();
        let bar = Scrollbar::vertical(&self.todo.list).id("todo-bar");
        let form = form.map(|f| {
            div()
                .flex_none()
                .px_4()
                .pt_3()
                .child(self.todo_form(&f, &tree, cx))
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(!empty, |e| e.child(self.run_bar(&tree, cx)))
            .children(form)
            .when(empty && up, |e| e.child(self.todo_empty(cx)))
            .when(!empty, |e| {
                e.child(
                    div()
                        .id("todo-area")
                        .relative()
                        .flex_1()
                        .min_h_0()
                        // Under the last line is the end of the whole tree.
                        .on_drop(cx.listener(|this, d: &Dragged, window, cx| {
                            let to = TodoChange::Move {
                                id: d.id,
                                parent: 0,
                                before: 0,
                            };
                            this.send(change(to), window, cx);
                        }))
                        .child(list)
                        .child(bar),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(24.))
                        .py_2()
                        .border_t_1()
                        .border_color(l.line)
                        .truncate()
                        .text_size(px(12.))
                        .text_color(l.faint)
                        .child(keys),
                )
            })
            .into_any_element()
    }

    /// What the page says while there is nothing.
    fn todo_empty(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let line = |text: &'static str| div().text_color(l.quiet).child(text);
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(24.))
            .child(
                div()
                    .max_w(px(460.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Nothing to do yet"),
                    )
                    .child(line(
                        "Write down what is to be done, in items that hold others. Agents work through what you mark as ready, from the top down, once you press Run.",
                    ))
                    .child(line(
                        "Or work it out in a chat: its agent proposes items, and you add the ones you want.",
                    ))
                    .child(
                        div()
                            .pt_2()
                            .flex()
                            .gap_3()
                            .child(self.todo_button("todo-first", "Add an item", true, cx, || {
                                act(Todoing::Form(Some(Form::default())))
                            }))
                            .child(self.todo_button("todo-plan", "Plan in a chat", false, cx, || {
                                act(Todoing::PlanIn(0))
                            })),
                    ),
            )
    }

    fn run_bar(&self, tree: &TodoTree, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let running = tree.running;
        let working = tree.working();
        let need = tree.need_you().count();
        let waits = tree.first().is_some();
        let n = tree.at_once.max(1);
        let state = match () {
            () if tree.pausing => Some("Pausing after this step".to_owned()),
            () if !running && !tree.why.is_empty() => Some(tree.why.clone()),
            () if running && working == 0 && !waits => Some("Waits for something ready".to_owned()),
            () => None,
        };
        let (name, on) = match () {
            () if tree.pausing => ("Stop now", false),
            () if running => ("Pause", false),
            () => ("Run", true),
        };
        let less = |id: &'static str, sign: &'static str, to: u64| {
            div()
                .id(id)
                .test_support()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .text_color(if to == 0 { l.faint } else { l.quiet })
                .hover(move |s| s.bg(l.hover))
                .on_click(self.sends(move || act(Todoing::AtOnce(to.max(1))), cx))
                .reach(&l)
                .child(sign)
        };
        div()
            .h(px(48.))
            .flex_none()
            .px(px(24.))
            .flex()
            .items_center()
            .gap_4()
            .border_b_1()
            .border_color(l.line)
            .text_size(px(13.))
            .child(
                self.todo_button("todo-run", name, on && waits, cx, move || {
                    act(Todoing::Run(on))
                }),
            )
            .when(working > 0, |e| {
                e.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(7.))
                        .text_color(l.accent)
                        .child(dot(Some(l.accent), 8.))
                        .child(format!("{working} working")),
                )
            })
            .when(need > 0, |e| {
                let text = format!("{need} need{} you", if need == 1 { "s" } else { "" });
                let go = || act(Todoing::Show(Shows::Needs));
                e.child(
                    self.todo_link("todo-needs", "", text, cx, go)
                        .text_color(l.warn),
                )
            })
            .children(state.map(|s| div().min_w_0().truncate().text_color(l.quiet).child(s)))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .text_color(l.quiet)
                    .child(less("todo-less", "−", n - 1))
                    .child(format!("{n} at once"))
                    .child(less("todo-more", "+", n + 1)),
            )
            .child(
                self.todo_link("todo-plan", "comment", "Plan in a chat", cx, || {
                    act(Todoing::PlanIn(0))
                }),
            )
            .child(self.todo_link("todo-add", "plus", "Add", cx, || {
                act(Todoing::Form(Some(Form::default())))
            }))
    }

    fn todo_lines(
        &mut self,
        range: std::ops::Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let store = self.store.clone();
        let (tree, lines, at): (Rc<TodoTree>, _, _) =
            store.with_state(|d| (d.todo.tree.clone(), d.todo.lines.clone(), d.todo.at));
        let keys = self.todo.keys.is_focused(window);
        let l = self.look;
        let end = range.end.min(lines.len());
        (range.start..end)
            .map(|i| {
                let at = tree.items[lines[i].at].id == at;
                let line = self.todo_line(&tree, &lines[i], at && keys, cx);
                // It is known where the keys go back to.
                let line = line.when(at && !keys, |e| e.bg(l.raised));
                line.into_any_element()
            })
            .collect()
    }

    fn todo_line(
        &self,
        tree: &TodoTree,
        line: &Line,
        on: bool,
        cx: &Context<Self>,
    ) -> ObservedElement<Stateful<Div>> {
        let l = self.look;
        let i = &tree.items[line.at];
        let (id, parent) = (i.id, i.parent);
        let ink = on.then_some(l.on_accent);
        let c = |c: Hsla| ink.unwrap_or(c);
        let quiet = i.progress.over() || i.mark == Mark::Draft;
        let steps = i.steps.iter().filter(|s| s.done).count();
        let word = match i.progress {
            Progress::Working if !i.steps.is_empty() => {
                format!("Working · {steps} of {}", i.steps.len())
            }
            Progress::Blocked if i.waits != 0 => {
                let on = tree.get(i.waits).map_or("", |w| w.title.as_str());
                format!("Waits for {on}")
            }
            Progress::Blocked if !i.why.is_empty() => format!("Waits: {}", i.why),
            Progress::Open if line.under && line.all > 0 => {
                format!("{} of {} done", line.done, line.all)
            }
            Progress::Open if tree.next == id => "Next".to_owned(),
            Progress::Open if i.from != 0 => {
                let from = tree.get(i.from).map(|f| format!("from {}", f.title));
                from.unwrap_or_default()
            }
            Progress::Open if i.mark == Mark::Ready && i.done_when.trim().is_empty() => {
                "Say when it's done".to_owned()
            }
            Progress::Open => String::new(),
            p => p.label().to_owned(),
        };
        let taken = Dragged {
            id,
            title: i.title.clone(),
        };
        let over = l.accent.opacity(0.18);
        div()
            .id(named("todo-line", id))
            .test_support()
            .relative()
            .group("todo-line")
            .h(px(ROW))
            .w_full()
            .pr_2()
            .pl(px(8. + 24. * line.depth as f32))
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(6.))
            .cursor_pointer()
            .when(on, |e| e.bg(l.picked))
            .when(!on, |e| e.hover(move |s| s.bg(l.hover)))
            .on_click(self.sends(move || act(Todoing::Open(id)), cx))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    let ask = Todoing::Ask(Purpose::Item, id.to_string());
                    this.send(act(ask), window, cx);
                }),
            )
            .on_drag(taken, move |d, _, _, cx| {
                cx.new(|_| Carried(d.title.clone(), l))
            })
            .drag_over::<Dragged>(move |s, _, _, _| s.bg(over))
            .on_drop(cx.listener(move |this, d: &Dragged, window, cx| {
                cx.stop_propagation();
                if d.id != id {
                    let into = TodoChange::Move {
                        id: d.id,
                        parent: id,
                        before: 0,
                    };
                    this.send(change(into), window, cx);
                }
            }))
            .child(
                div()
                    .id(named("todo-fold", id))
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(line.under, |e| {
                        e.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.send(act(Todoing::Fold(id)), window, cx);
                        }))
                        .child(self.arrow(line.open).text_color(c(l.faint)))
                    }),
            )
            .child(state(i, ink, &l))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(c(if quiet { l.quiet } else { l.text }))
                    .when(i.progress == Progress::Dropped, gpui::Styled::line_through)
                    .child(SharedString::from(i.title.clone())),
            )
            .when(!i.progress.over(), |e| e.children(tag(i.mark, ink, &l)))
            .child(div().flex_1())
            .when(!i.links.is_empty(), |e| {
                e.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(3.))
                        .text_size(px(12.))
                        .text_color(c(l.faint))
                        .child(icon("external", 11.).text_color(c(l.faint)))
                        .child(i.links.len().to_string()),
                )
            })
            .when(!word.is_empty(), |e| {
                e.child(
                    div()
                        .flex_none()
                        .max_w(px(260.))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(c(color_of(i, &l)))
                        .child(word),
                )
            })
            // What is let go of between two lines goes there, and not into one of them.
            .child(
                div()
                    .id(named("todo-between", id))
                    .absolute()
                    .top(px(-4.))
                    .left(px(8. + 24. * line.depth as f32))
                    .right_0()
                    .h(px(10.))
                    .drag_over::<Dragged>(move |s, _, _, _| s.border_t_2().border_color(l.accent))
                    .on_drop(cx.listener(move |this, d: &Dragged, window, cx| {
                        cx.stop_propagation();
                        if d.id != id {
                            let to = TodoChange::Move {
                                id: d.id,
                                parent,
                                before: id,
                            };
                            this.send(change(to), window, cx);
                        }
                    })),
            )
    }

    /// The boxes that an item is written in.
    fn todo_form(&self, f: &Form, tree: &TodoTree, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let new = f.id == 0;
        let place = tree.get(f.parent).map(|p| format!("In {}", p.title));
        let marks = Mark::ALL.into_iter().enumerate().map(|(n, m)| {
            let on = f.mark == m;
            let can = tree.may_stand("", m, f.parent).is_ok();
            let form = f.clone();
            div()
                .id(named("todo-mark", n))
                .px_2()
                .h(px(24.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(12.5))
                .text_color(if on { l.text } else { l.faint })
                .when(on, |e| e.bg(l.field))
                .when(!can, |e| e.opacity(0.45))
                .when(can, |e| {
                    e.cursor_pointer()
                        .hover(move |s| s.bg(l.hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            // The words stay as they are in the boxes.
                            let form = Form {
                                mark: m,
                                ..form.clone()
                            };
                            this.send(act(Todoing::Form(Some(form))), window, cx);
                        }))
                        .reach(&l)
                })
                .child(m.label())
        });
        let marks: Vec<_> = marks.collect();
        card(&l)
            .key_context("Setting")
            .border_color(l.accent)
            .p_3()
            .gap_2()
            .when_some(place.filter(|_| new), |e, p| {
                e.child(div().text_size(px(12.)).text_color(l.faint).child(p))
            })
            .child(self.todo_boxes())
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.save_button(if new { "Add" } else { "Save" }, cx))
                    .child(self.todo_button("todo-leave", "Cancel", false, cx, || {
                        act(Todoing::Form(None))
                    }))
                    .child(div().flex_1())
                    .when(new, |e| e.children(marks)),
            )
            .into_any_element()
    }

    fn save_button(&self, name: &'static str, cx: &Context<Self>) -> impl IntoElement + use<> {
        self.todo_button("todo-save", name, true, cx, || Action::Tick)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.save_form(false, window, cx);
            }))
    }

    fn todo_boxes(&self) -> impl IntoElement + use<> {
        let l = self.look;
        let field = || {
            div()
                .w_full()
                .px_2()
                .py(px(5.))
                .rounded(px(7.))
                .bg(l.field)
                .text_size(px(13.5))
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(field().child(Input::new(&self.todo.title)))
            .child(field().child(Textarea::new(&self.todo.done)))
    }

    // ------------------------------------------------------------ what needs the person

    fn todo_needs(&self, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let store = self.store.clone();
        let tree = store.with_state(|d| d.todo.tree.clone());
        let mut cards = Vec::new();
        for i in tree.need_you() {
            let mut over: Vec<&str> = tree.above(i.id).map(|a| a.title.as_str()).collect();
            over.reverse();
            let id = i.id;
            let head = div()
                .id(named("todo-need", id))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_click(self.sends(move || act(Todoing::Open(id)), cx))
                .reach(&l)
                .child(state(i, None, &l))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(i.title.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(l.faint)
                        .child(over.join(" › ")),
                );
            cards.push(
                card(&l)
                    .p_4()
                    .gap_3()
                    .child(head)
                    .children(self.todo_ask(i, cx)),
            );
        }
        let nothing = cards.is_empty();
        div()
            .id("todo-needs-page")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .p(px(24.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(cards)
                    .when(nothing, |e| {
                        e.child(
                            div()
                                .text_color(l.faint)
                                .child("Nothing waits for you. Esc goes back to the tree."),
                        )
                    }),
            )
            .into_any_element()
    }

    /// What an item wants of the person, and the ways to answer.
    fn todo_ask(&self, i: &TodoItem, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let id = i.id;
        let ask = i.ask.as_ref()?;
        let writes = self.todo.writes == Some(id);
        let write = move || act(Todoing::Write(Some(id)));
        let button = |n: &'static str, name: &'static str, first| {
            move |go: Action| self.todo_button(named(n, id), name, first, cx, move || go.clone())
        };
        let text = if ask.text.is_empty() {
            i.why.clone()
        } else {
            ask.text.clone()
        };
        let mut ways: Vec<AnyElement> = Vec::new();
        match ask.kind {
            AskKind::Question => {
                for (n, c) in ask.choices.iter().enumerate() {
                    let text = c.clone();
                    let go = move || {
                        act(Todoing::Say {
                            id,
                            text: text.clone(),
                        })
                    };
                    let key = SharedString::from(format!("todo-choice-{id}-{n}"));
                    ways.push(
                        self.todo_button(key, c.clone(), false, cx, go)
                            .into_any_element(),
                    );
                }
                ways.push(
                    button("todo-answer", "Write an answer", ways.is_empty())(write())
                        .into_any_element(),
                );
            }
            AskKind::Permission => {
                let allow = |yes| act(Todoing::Allow { id, yes });
                ways.push(button("todo-allow", "Allow once", true)(allow(true)).into_any_element());
                ways.push(button("todo-deny", "Don't", false)(allow(false)).into_any_element());
                let chat = act(Todoing::Chat(id));
                ways.push(
                    button("todo-more-ways", "See it in the chat", false)(chat).into_any_element(),
                );
            }
            AskKind::Done => {
                let agree = change(TodoChange::Agree { id });
                ways.push(button("todo-agree", "Yes, it's done", true)(agree).into_any_element());
                ways.push(button("todo-not-yet", "Not yet", false)(write()).into_any_element());
            }
            AskKind::Stopped => {
                let on = act(Todoing::RunOne { id, on: true });
                ways.push(button("todo-go-on", "Go on", true)(on).into_any_element());
                ways.push(
                    button("todo-tell", "Tell it something", false)(write()).into_any_element(),
                );
                let agree = change(TodoChange::Agree { id });
                ways.push(button("todo-is-done", "It's done", false)(agree).into_any_element());
            }
        }
        let label = match ask.kind {
            AskKind::Question => "It asks",
            AskKind::Permission => "It wants to run",
            AskKind::Done => "It says it's done",
            AskKind::Stopped => "It stopped",
        };
        let mono = ask.kind == AskKind::Permission;
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_size(px(12.5)).text_color(l.warn).child(label))
                        .when(!text.is_empty(), |e| {
                            e.child(
                                div()
                                    .when(mono, |e| {
                                        e.font_family(crate::look::MONO).text_size(px(13.))
                                    })
                                    .child(text),
                            )
                        }),
                )
                .when(writes, |e| {
                    e.child(
                        div()
                            .key_context("Setting")
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px_2()
                                    .py(px(5.))
                                    .rounded(px(7.))
                                    .bg(l.field)
                                    .child(Input::new(&self.todo.say)),
                            )
                            .child(
                                self.todo_button(named("todo-send", id), "Send", true, cx, || {
                                    Action::Tick
                                })
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, window, cx| {
                                        this.say_it(window, cx);
                                    },
                                )),
                            ),
                    )
                })
                .when(!writes, |e| {
                    e.child(div().flex().flex_wrap().gap_2().children(ways))
                })
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------ an item

    /// What the bar at the top shows at its right of the item in view.
    pub(super) fn item_state(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let i = store.with_state(|d| {
            let pages = d.settings.is_some() || d.archive.is_some() || d.page.is_some();
            d.item_in_view().filter(|_| !pages).cloned()
        })?;
        let id = i.id;
        let works = i.progress == Progress::Working;
        let runs = works || i.progress == Progress::Open && i.mark == Mark::Ready;
        let word = match i.progress {
            Progress::Open => None,
            p => Some(p.label()),
        };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .text_size(px(13.))
                .children(word.map(|w| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(color_of(&i, &l))
                        .child(state(&i, None, &l))
                        .child(w)
                }))
                .children(tag(i.mark, None, &l))
                .when(runs, |e| {
                    let name = if works { "Stop" } else { "Run it" };
                    e.child(self.todo_button("todo-run-one", name, false, cx, move || {
                        act(Todoing::RunOne { id, on: !works })
                    }))
                })
                .child(
                    self.todo_button("todo-item-more", "More", false, cx, move || {
                        act(Todoing::Ask(Purpose::Item, id.to_string()))
                    }),
                )
                .into_any_element(),
        )
    }

    /// The words of the item in view: `alone`, or beside its chat.
    fn todo_item(&self, alone: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let (i, tree, form) = store.with_state(|d| {
            let i = d.item_in_view()?.clone();
            Some((i, d.todo.tree.clone(), d.todo.form.clone()))
        })?;
        let id = i.id;
        let edits = form.as_ref().filter(|f| f.id == id);
        let adds = form.as_ref().filter(|f| f.id == 0 && f.parent == id);
        let part = || div().flex().flex_col().gap_2();
        let to_tree = self.todo_link("todo-back", "chevron-left", "All items", cx, || {
            act(Todoing::Show(Shows::Tree))
        });
        let mut parts: Vec<AnyElement> = Vec::new();
        if let Some(ask) = self.todo_ask(&i, cx) {
            parts.push(
                card(&l)
                    .border_color(l.warn)
                    .p_3()
                    .child(ask)
                    .into_any_element(),
            );
        }
        if let Some(f) = edits {
            parts.push(self.todo_form(f, &tree, cx));
        } else {
            let own = i.clone();
            let edit = self.todo_link("todo-edit", "pen", "Edit", cx, move || {
                act(Todoing::Form(Some(Form::of(&own))))
            });
            let words = |text: &str| {
                let lines = text.lines().filter(|t| !t.trim().is_empty());
                let lines = lines.map(|t| div().child(t.trim().to_owned()));
                div().flex().flex_col().gap_1().children(lines)
            };
            let none = i.done_when.trim().is_empty();
            parts.push(
                part()
                    .child(
                        div()
                            .flex()
                            .child(heading("Done when", &l).flex_1())
                            .child(edit),
                    )
                    .when(!none, |e| e.child(words(&i.done_when)))
                    .when(none, |e| {
                        e.child(
                            div()
                                .text_color(l.faint)
                                .child("It doesn't say yet, so no agent begins it."),
                        )
                    })
                    .when(!i.notes.trim().is_empty(), |e| {
                        e.child(words(&i.notes).text_color(l.quiet))
                    })
                    .into_any_element(),
            );
        }
        if !i.steps.is_empty() {
            let mut next = i.progress == Progress::Working;
            let steps = i.steps.iter().map(|s| {
                let now = !s.done && std::mem::take(&mut next);
                let mark = if s.done {
                    div().child(icon("check", 13.).text_color(l.good))
                } else if now {
                    div().size(px(7.)).rounded_full().bg(l.accent)
                } else {
                    let e = div().size(px(6.)).rounded_full();
                    e.border_1().border_color(l.faint)
                };
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .w(px(15.))
                            .h(px(22.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(mark),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(if s.done { l.faint } else { l.text })
                            .child(s.text.clone()),
                    )
            });
            let steps: Vec<_> = steps.collect();
            parts.push(
                part()
                    .child(heading("Steps, by the agent", &l))
                    .children(steps)
                    .into_any_element(),
            );
        }
        let under: Vec<_> = tree.children(id).collect();
        let open = i.progress == Progress::Open;
        if !under.is_empty() || adds.is_some() || open {
            let (done, all) = tree.count(id);
            let lines = under.iter().take(60).map(|c| {
                let to = c.id;
                div()
                    .id(named("todo-under", to))
                    .h(px(28.))
                    .px_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(l.hover))
                    .on_click(self.sends(move || act(Todoing::Open(to)), cx))
                    .reach(&l)
                    .child(state(c, None, &l))
                    .child(div().min_w_0().truncate().child(c.title.clone()))
                    .children(tag(c.mark, None, &l))
            });
            let lines: Vec<_> = lines.collect();
            let more = under.len().saturating_sub(60);
            let new = move || {
                act(Todoing::Form(Some(Form {
                    parent: id,
                    ..Form::default()
                })))
            };
            let session = i.session.clone();
            parts.push(
                part()
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .child(heading("Items in it", &l).flex_1())
                            .when(all > 0, |e| {
                                e.child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(l.faint)
                                        .child(format!("{done} of {all} done")),
                                )
                            }),
                    )
                    .child(div().flex().flex_col().children(lines))
                    .when(more > 0, |e| {
                        e.child(div().text_color(l.faint).child(format!("and {more} more")))
                    })
                    .children(adds.map(|f| self.todo_form(f, &tree, cx)))
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .child(self.todo_link("todo-add-in", "plus", "Add one", cx, new))
                            .when(!session.is_empty(), |e| {
                                let name = "Have its chat propose some";
                                e.child(self.todo_link(
                                    "todo-propose",
                                    "comment",
                                    name,
                                    cx,
                                    move || act(Todoing::Propose(session.clone())),
                                ))
                            }),
                    )
                    .into_any_element(),
            );
        }
        parts.push(
            part()
                .child(heading("Links", &l))
                .when(!i.links.is_empty(), |e| {
                    let rows = i.links.iter().map(|a| self.todo_attached(id, a, cx));
                    let rows: Vec<_> = rows.collect();
                    e.child(card(&l).p_1().children(rows))
                })
                .child(div().flex().child(self.todo_link(
                    "todo-attach",
                    "plus",
                    "Attach a link or a file",
                    cx,
                    move || act(Todoing::Ask(Purpose::ItemLink, id.to_string())),
                )))
                .into_any_element(),
        );
        if !i.suggestions.is_empty() {
            let rows = i.suggestions.iter().map(|s| {
                let n = s.id;
                let take = move |mark| {
                    move || {
                        change(TodoChange::Accept {
                            id,
                            suggestion: n,
                            mark: Some(mark),
                        })
                    }
                };
                let drop = move || change(TodoChange::Dismiss { id, suggestion: n });
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(s.title.clone())
                    .when(!s.done_when.is_empty(), |e| {
                        e.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(l.faint)
                                .child(format!("Done when: {}", s.done_when)),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .child(self.todo_link(
                                named("todo-take-draft", n),
                                "plus",
                                "Add as a draft",
                                cx,
                                take(Mark::Draft),
                            ))
                            .child(self.todo_link(
                                named("todo-take-ready", n),
                                "",
                                "Add as ready",
                                cx,
                                take(Mark::Ready),
                            ))
                            .child(self.todo_link(
                                named("todo-dismiss", n),
                                "",
                                "Dismiss",
                                cx,
                                drop,
                            )),
                    )
            });
            let rows: Vec<_> = rows.collect();
            parts.push(
                part()
                    .gap_3()
                    .child(heading("Its agent thought of these for later", &l))
                    .children(rows)
                    .into_any_element(),
            );
        }
        let mut about = Vec::new();
        if let Some(from) = tree.get(i.from) {
            about.push(format!("It came up in \"{}\".", from.title));
        }
        match (i.progress, tree.held_back(id)) {
            (Progress::Blocked, _) => {
                let on = tree.get(i.waits).map_or(i.why.as_str(), |w| &w.title);
                about.push(format!("It waits for {on}."));
            }
            (Progress::Open, Some("in a draft")) => {
                about.push("It stands in a draft, so no agent begins it.".to_owned());
            }
            _ => {}
        }
        if !i.folder.is_empty() {
            let home = store.with_state(|d| d.home.clone());
            about.push(cheaphand_text::tilde(&i.folder, &home));
        }
        let chat = i.session.is_empty();
        Some(
            div()
                .id("todo-item")
                .h_full()
                .min_h_0()
                .overflow_y_scroll()
                .when(alone, gpui::Styled::w_full)
                .when(!alone, |e| {
                    e.w(px(WORDS)).flex_none().border_r_1().border_color(l.line)
                })
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .w_full()
                        .max_w(px(760.))
                        .px(px(24.))
                        .py(px(18.))
                        .flex()
                        .flex_col()
                        .gap(px(22.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(to_tree)
                                .child(div().flex_1())
                                .when(alone && !chat, |e| {
                                    // There is no room for both.
                                    e.child(self.todo_button(
                                        "todo-to-chat",
                                        "Its chat",
                                        false,
                                        cx,
                                        || act(Todoing::Words(false)),
                                    ))
                                })
                                .when(alone && chat, |e| {
                                    e.child(self.todo_button(
                                        "todo-chat",
                                        "Start a chat about it",
                                        false,
                                        cx,
                                        move || act(Todoing::Chat(id)),
                                    ))
                                }),
                        )
                        .children(parts)
                        .when(!about.is_empty(), |e| {
                            e.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .text_size(px(12.5))
                                    .text_color(l.faint)
                                    .children(about),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    fn todo_attached(
        &self,
        id: u64,
        a: &Attachment,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let l = self.look;
        let it = a.clone();
        let link = a.id;
        let name = match a.kind {
            AttachmentKind::Pull => "pull",
            AttachmentKind::Review => "diff",
            AttachmentKind::Web => "external",
            AttachmentKind::File => "file",
        };
        let open = cx.listener(move |this, _: &ClickEvent, window, cx| match it.kind {
            AttachmentKind::Pull => {
                let attachment = it.clone();
                let again = false;
                this.send(Action::Pull { attachment, again }, window, cx);
            }
            AttachmentKind::Review => {
                this.send(Action::ReviewNamed(it.name.clone()), window, cx);
            }
            AttachmentKind::Web => cx.open_url(&it.target),
            AttachmentKind::File => cx.open_with_system(std::path::Path::new(&it.target)),
        });
        div()
            .id(named("todo-link", link))
            .group("todo-link")
            .px_2()
            .py(px(5.))
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(7.))
            .cursor_pointer()
            .hover(move |s| s.bg(l.hover))
            .on_click(open)
            .reach(&l)
            .child(icon(name, 13.).text_color(l.quiet))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(l.accent)
                    .child(a.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(20.))
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(l.faint)
                    // The address of a page says where it is.
                    .when(a.kind != AttachmentKind::Web, |e| e.child(a.about.clone())),
            )
            .child(
                div()
                    .id(named("todo-unlink", link))
                    .flex_none()
                    .invisible()
                    .group_hover("todo-link", |s| s.visible())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.send(change(TodoChange::Detach { id, link }), window, cx);
                    }))
                    .child(icon("x", 12.).text_color(l.faint)),
            )
    }

    // ------------------------------------------------------------ beside the conversation

    /// What stands around the conversation of the session in view.
    pub(super) fn todo_sides(&self, alone: bool, cx: &mut Context<Self>) -> Sides {
        let store = self.store.clone();
        let (there, item, words) = store.with_state(|d| {
            let pages = d.settings.is_some() || d.archive.is_some() || d.page.is_some();
            let there = !pages && d.todo.shows.is_none();
            (there, d.item_in_view().is_some(), d.todo.words)
        });
        if !there {
            return Sides::default();
        }
        let plan = store.with_state(|d| {
            let (session, p) = d.plan_in_view().filter(|p| p.1.open)?;
            let beside = d.in_view().chat.session != session;
            Some((session.to_owned(), p.clone(), beside))
        });
        let plan = plan.map(|(session, p, beside)| (self.plan(&session, &p, beside, cx), beside));
        let item = (item && (words || !alone)).then(|| self.todo_item(alone, cx));
        Sides {
            item: item.flatten(),
            plan,
        }
    }

    /// A line over the conversation, for what of the tree has to do with it and isn't in view.
    pub(super) fn todo_strip(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let alone = self.alone(window);
        let (plan, item) = store.with_state(|d| {
            let plan = d.plan_in_view().filter(|p| !p.1.open);
            let plan = plan.map(|(s, p)| (s.to_owned(), p.items.len()));
            (plan, d.item_in_view().is_some() && alone)
        });
        let line = |text: String, go: AnyElement| {
            div()
                .flex_none()
                .px_4()
                .h(px(34.))
                .flex()
                .items_center()
                .gap_3()
                .border_b_1()
                .border_color(l.line)
                .text_size(px(13.))
                .child(div().flex_1().min_w_0().truncate().child(text))
                .child(go)
                .into_any_element()
        };
        if let Some((session, n)) = plan {
            let go = self.todo_link("todo-look", "", "Look at them", cx, move || {
                act(Todoing::Plan(session.clone(), Planning::Open(true)))
            });
            return Some(line(
                format!("{} proposed for the todo tree", plural(n, "item")),
                go.into_any_element(),
            ));
        }
        item.then(|| {
            let go = self.todo_link("todo-words", "", "What it says", cx, || {
                act(Todoing::Words(true))
            });
            line("The chat of a todo item".to_owned(), go.into_any_element())
        })
    }

    /// The items that an agent proposes, to be changed and added.
    fn plan(&self, session: &str, p: &Plan, beside: bool, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let into = self.store.with_state(|d| {
            let i = d.todo.tree.get(p.parent)?;
            Some(cheaphand_text::one_line(&i.title))
        });
        let picked = p.picked();
        let does = |it: Planning| {
            let session = session.to_owned();
            move || act(Todoing::Plan(session.clone(), it.clone()))
        };
        let rows = p.items.iter().enumerate();
        let rows = rows.map(|(at, i)| self.planned(session, at, i, p.edits == Some(at), cx));
        let rows: Vec<_> = rows.collect();
        let title = into.map_or("Proposed items".to_owned(), |t| format!("Proposed for {t}"));
        let about = format!(
            "{}. Only what you add gets into the tree.",
            plural(p.items.len(), "item")
        );
        div()
            .id("plan")
            .h_full()
            .min_h_0()
            .when(beside, |e| e.flex_1().min_w_0())
            .when(!beside, |e| {
                e.w(px(PLAN))
                    .max_w_full()
                    .flex_none()
                    .border_l_1()
                    .border_color(l.line)
            })
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px_4()
                    .pt_3()
                    .pb_2()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(div().text_size(px(12.5)).text_color(l.faint).child(about)),
                    )
                    .child(
                        div()
                            .id("plan-later")
                            .size(px(24.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(l.hover))
                            .on_click(self.sends(does(Planning::Open(false)), cx))
                            .reach(&l)
                            .child(icon("x", 14.).text_color(l.quiet)),
                    ),
            )
            .child(
                div()
                    .id("plan-items")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_3()
                    .border_t_1()
                    .border_color(l.line)
                    .py_2()
                    .children(rows),
            )
            .child(
                div()
                    .flex_none()
                    .px_4()
                    .py_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(l.line)
                    .child(self.todo_button(
                        "plan-ready",
                        format!("Add {picked} as ready"),
                        picked > 0,
                        cx,
                        does(Planning::Add(Mark::Ready)),
                    ))
                    .child(self.todo_button(
                        "plan-drafts",
                        if picked == 1 {
                            "Add as a draft"
                        } else {
                            "Add as drafts"
                        },
                        false,
                        cx,
                        does(Planning::Add(Mark::Draft)),
                    ))
                    .child(div().flex_1())
                    .child(
                        self.todo_link("plan-leave", "", "Don't add", cx, does(Planning::Leave))
                            .text_color(l.quiet),
                    ),
            )
            .into_any_element()
    }

    fn planned(
        &self,
        session: &str,
        at: usize,
        i: &Planned,
        edits: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let does = |it: Planning| {
            let session = session.to_owned();
            move || act(Todoing::Plan(session.clone(), it.clone()))
        };
        let row = div()
            .id(named("planned", at))
            .group("planned")
            .py(px(6.))
            .pr_1()
            .pl(px(4. + 24. * i.depth as f32))
            .flex()
            .gap_3();
        if edits {
            return row
                .key_context("Setting")
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(self.todo_boxes())
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(self.save_button("Keep", cx))
                                .child(self.todo_button(
                                    "plan-back",
                                    "Cancel",
                                    false,
                                    cx,
                                    does(Planning::Edit(None)),
                                )),
                        ),
                )
                .into_any_element();
        }
        let small = |name: &'static str, picture: &'static str, it: Planning| {
            div()
                .id(named(name, at))
                .test_support()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(move |s| s.bg(l.line))
                .on_click(self.sends(does(it), cx))
                .reach(&l)
                .child(icon(picture, 12.).text_color(l.quiet))
        };
        let on = i.on;
        row.rounded(px(7.))
            .hover(move |s| s.bg(l.raised))
            .child(
                div()
                    .id(named("plan-pick", at))
                    .test_support()
                    .mt(px(3.))
                    .size(px(16.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(on, |e| {
                        e.bg(l.picked)
                            .child(icon("check", 11.).text_color(l.on_accent))
                    })
                    .when(!on, |e| e.border(px(1.5)).border_color(l.faint))
                    .on_click(self.sends(does(Planning::Pick(at)), cx))
                    .reach(&l),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_color(if on { l.text } else { l.faint })
                            .child(i.title.clone()),
                    )
                    .when(!i.done_when.is_empty(), |e| {
                        e.child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(18.))
                                .text_color(l.faint)
                                .child(format!("Done when: {}", i.done_when)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(2.))
                    .invisible()
                    .group_hover("planned", |s| s.visible())
                    .child(small(
                        "plan-up",
                        "arrow-up",
                        Planning::Shift { at, back: true },
                    ))
                    .child(small(
                        "plan-down",
                        "chevron-down",
                        Planning::Shift { at, back: false },
                    )),
            )
            .child(small("plan-edit", "pen", Planning::Edit(Some(at))))
            .into_any_element()
    }
}
