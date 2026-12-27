//! What stands under the conversation: what goes on, a list or a question, and the message box.

use std::cell::RefCell;

use cheaphand_protocol::{AgentMode, GoalState, Permissions};
use cheaphand_text::{duration, first_line, plural};
use cheaphand_view::{Asked, Chat, Choice, Form, Item, Menu, Pick, Subject, plain_command};
use gpui::TestSupportExt as _;
use gpui::base::Input;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, Hsla, Point, ScrollHandle, SharedString,
    Window, canvas, div, uniform_list,
};

use super::reach::Reach as _;
use super::sessions::{head_of, line_of};
use super::side::ROW;
use super::talk::WIDE;
use super::{Shell, icon};
use crate::desk::{Action, Do};
use crate::look::{Look, MONO, px};
use crate::machines::short;
use crate::marks::{Row, Scroll};

/// Most lines of a list in view.
const LIST: usize = 9;
/// Lines of the table of sessions, which has more to say.
const TABLE: usize = 12;
/// Most height of what a question is about.
const ASKED: f32 = 220.;
/// What stands around a list or a question: the bar of the window, the message box and their own.
const AROUND: f32 = 262.;
/// A window that is lower than this has no room for what the keys do.
const LOW: f32 = 480.;

/// What the window keeps of a question in view.
#[derive(Default)]
pub(super) struct Asking {
    /// How far what it is about is scrolled, and whether there is more of it than shows.
    body: ScrollHandle,
    more: bool,
    answers: ScrollHandle,
    /// The question, and the answer that was brought into view last.
    at: RefCell<(String, usize)>,
}
/// Most height of the answers to it.
const OFFERS: f32 = 330.;

impl Shell {
    pub(super) fn below(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.clone();
        store.with_state(|d| {
            let c = &d.in_view().chat;
            let over = if let Some(m) = c.menu.as_ref().filter(|_| !d.picks_beside()) {
                Some(self.menu(m, c.about_chosen(), cx))
            } else if let Some(card) = self.paste_card(c, false, cx) {
                Some(card)
            } else {
                // One of the sub-agent that is open stands with that one.
                let there = |q: &&Asked| {
                    let b = d.in_view().beside.as_ref();
                    b.is_none_or(|b| !b.chat.questions.iter().any(|o| o.id == q.id))
                };
                let q = c.questions.first().filter(there);
                q.map(|q| self.question(c, q, &c.covers(), cx))
            };
            let line = self.waiting(c, cx);
            let unsent = (!d.picks_beside())
                .then(|| d.in_view().unsent())
                .filter(|n| *n > 0);
            let unsent = unsent.map(|n| self.unsent(n, cx));
            div()
                .key_context("Composer")
                .w_full()
                .flex_none()
                .flex()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .max_w(px(WIDE))
                        .px(px(24.))
                        .pb(px(18.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(self.state_or_works(c, cx))
                                .children(self.at_work(c, cx)),
                        )
                        .children(over)
                        .children(line)
                        .children(unsent)
                        .child(self.message_box(c, cx)),
                )
                .into_any_element()
        })
    }

    /// Comments that were written on changes and that the agent doesn't have yet.
    fn unsent(&self, n: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let word = |id: &'static str, name: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .px_1()
                .rounded(px(5.))
                .text_color(l.accent)
                .hover(move |s| s.bg(l.hover))
                .child(name)
        };
        div()
            .id("unsent")
            .h(px(26.))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(13.))
            .child(icon("comment", 13.).text_color(l.faint))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(l.quiet)
                    .child(format!("{} not sent", plural(n, "comment"))),
            )
            .child(div().flex_1())
            .child(
                word("unsent-show", "Show")
                    .on_click(self.sends(|| Action::Unsent, cx))
                    .reach(&l),
            )
            .child(
                word("unsent-send", "Send")
                    .on_click(self.sends(|| Action::SendNotes, cx))
                    .reach(&l),
            )
    }

    /// How much is at work besides the turn itself. A click lists it.
    fn at_work(&self, c: &Chat, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let l = self.look;
        let works = c.work_line();
        (!works.is_empty() && c.still_at_work().is_none()).then(|| {
            div()
                .id("at-work")
                .flex_none()
                .px_1()
                .rounded(px(5.))
                .text_size(px(12.))
                .text_color(l.quiet)
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .on_click(self.does(Do::Slash("tasks".into()), cx))
                .child(format!("{works} at work"))
                .reach(&l)
        })
    }

    /// The same line. Where it says how much is at work, a click lists that.
    fn state_or_works(&self, c: &Chat, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let line = div().flex_1().min_w_0();
        if c.still_at_work().is_none() {
            return line.child(self.state(c, cx)).into_any_element();
        }
        let works = div()
            .id("still-at-work")
            .min_w_0()
            .rounded(px(5.))
            .cursor_pointer()
            .hover(move |s| s.bg(l.hover))
            .on_click(self.does(Do::Slash("tasks".into()), cx))
            .child(self.state(c, cx))
            .reach(&l);
        line.flex().child(works).into_any_element()
    }

    /// What goes on, in one line that always is there.
    pub(super) fn state(&self, c: &Chat, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let (text, color, moves) = state_of(c, &l);
        let area = ("state", u64::from(c.is_beside()));
        self.marks.row(area, Row::default());
        let text = self.marks.words(text);
        // There a click lists what is at work.
        let text = if c.still_at_work().is_some() {
            text.leads()
        } else {
            text
        };
        let text = self.markable(area, Scroll::Nothing, text, cx);
        div()
            .h(px(26.))
            .px_1()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(12.))
            .text_color(color)
            .when(moves, |e| {
                e.child(super::side::dot(Some(l.accent.opacity(self.pulse())), 7.))
            })
            .child(div().min_w_0().truncate().child(text))
    }

    fn message_box(&self, c: &Chat, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let stops = (c.busy || c.compacting) && c.is_blank() && c.questions.is_empty();
        let (picture, it, color) = if stops {
            ("stop", Do::Stop, l.text)
        } else {
            ("arrow-up", Do::Submit { queue: false }, l.on_accent)
        };
        // What is ticked goes on with it too.
        let ticked = c.form().is_some_and(Form::has_answer);
        let empty = c.is_blank() && !stops && !ticked;
        let u = c.usage;
        let near = u.near();
        let context = (u.limit > 0).then(|| {
            let color = if near { l.warn } else { l.faint };
            let text = u.told();
            self.pill(
                "context",
                text.into(),
                color,
                Do::Slash("context".into()),
                cx,
            )
        });
        let shell = c.shell();
        let (mode, mode_color) = match (shell, c.mode) {
            (Some(s), _) => (s.label(), l.kind),
            (_, AgentMode::Chat) => ("Chat", l.faint),
            (_, AgentMode::Plan) => ("Plan", l.accent),
            (_, AgentMode::Autopilot) => ("Autopilot", l.accent),
        };
        let goal = c.goal.as_ref().map(|g| {
            let text = if g.state == GoalState::Paused {
                "Goal paused".to_owned()
            } else {
                format!("Goal, turn {}", g.turns + 1)
            };
            self.pill("goal", text.into(), l.accent, Do::Slash("goal".into()), cx)
                .reach(&l)
        });
        // What can wait shows once the hand is at the box; the commands show it too.
        let waits = |e: AnyElement| {
            div()
                // It is the first to give way in a narrow window.
                .flex_shrink(1000.)
                .min_w_0()
                .overflow_hidden()
                .invisible()
                .group_hover("box", |s| s.visible())
                .child(e)
        };
        Self::takes_pastes(div(), cx)
            .id("box")
            .group("box")
            .rounded(px(12.))
            .border_1()
            .border_color(if shell.is_some() { l.kind } else { l.line })
            .bg(if l.dark { l.raised } else { l.ground })
            .shadow_sm()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| this.write_on(window, cx)),
            )
            .child(
                div()
                    .px(px(14.))
                    .pt(px(11.))
                    .pb(px(6.))
                    .child(self.writing(false, cx)),
            )
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(self.how_it_runs(c, cx))
                    .child({
                        // A click leaves the shell mode, or lists those of the agent.
                        let it = match shell {
                            Some(_) => Do::Escape,
                            None => Do::Slash("mode".into()),
                        };
                        self.pill("mode", mode.into(), mode_color, it, cx).reach(&l)
                    })
                    .children(goal)
                    .child(div().flex_1())
                    .children(context.map(|c| {
                        let c = c.into_any_element();
                        if near { c } else { waits(c).into_any_element() }
                    }))
                    .children(c.spend().map(|s| {
                        let usage = Do::Slash("usage".into());
                        div()
                            .flex_shrink(500.)
                            .min_w_0()
                            .overflow_hidden()
                            .child(self.pill("spend", s.into(), l.faint, usage, cx).reach(&l))
                    }))
                    .child(
                        div()
                            .id("send")
                            .ml_1()
                            .size(px(28.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .bg(if stops {
                                l.hover
                            } else if empty {
                                l.line
                            } else {
                                l.accent
                            })
                            .cursor_pointer()
                            // It stops what it only just sent otherwise.
                            .on_click(self.does_once(it, cx))
                            .reach_on(l.on_accent)
                            .child(icon(picture, 16.).text_color(if empty {
                                l.faint
                            } else {
                                color
                            }))
                            .test_support(),
                    ),
            )
    }

    /// What runs without asking and which model it is, side by side: a click opens the list of
    /// either, and closes it again.
    pub(super) fn how_it_runs(&self, c: &Chat, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let open = |fits: fn(&Pick) -> bool| {
            let m = c.menu.as_ref().filter(|m| !m.typed);
            m.is_some_and(|m| m.chosen().is_some_and(|i| fits(&i.pick)))
        };
        let click = |open: bool, line: &str| {
            if open {
                Do::CloseMenu
            } else {
                Do::Slash(line.to_owned())
            }
        };
        let runs = click(
            open(|p| matches!(p, Pick::Permissions(_) | Pick::Rules | Pick::Rule(_))),
            "permissions",
        );
        let models = click(open(|p| matches!(p, Pick::Model(_))), "model");
        let text = cheaphand_view::settings::runs(c.permissions);
        let color = match c.permissions {
            Permissions::Ask => l.quiet,
            Permissions::Auto | Permissions::All => l.warn,
            Permissions::Edits | Permissions::Never => l.accent,
        };
        div()
            .flex()
            .min_w_0()
            .items_center()
            .gap_1()
            .child(
                self.pill("permissions", text.into(), color, runs, cx)
                    .reach(&l),
            )
            .child(
                self.pill("model", model_of(c).into(), l.quiet, models, cx)
                    .flex_shrink(1.)
                    .min_w_0()
                    .reach(&l),
            )
    }

    fn pill(
        &self,
        id: &'static str,
        text: SharedString,
        color: Hsla,
        it: Do,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        div()
            .id(id)
            .h(px(26.))
            .px_2()
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(7.))
            .text_size(px(12.))
            .text_color(color)
            .cursor_pointer()
            .hover(move |s| s.bg(l.hover))
            .on_click(self.does(it, cx))
            .child(div().min_w_0().truncate().child(text))
    }

    // ------------------------------------------------------------ over the message box

    /// What a list or a question stands in.
    pub(super) fn card(&self) -> gpui::Div {
        let l = self.look;
        div()
            .mb_2()
            .rounded(px(12.))
            .border_1()
            .border_color(l.line)
            .bg(if l.dark { l.raised } else { l.ground })
            .shadow_md()
            .overflow_hidden()
    }

    /// How much height there is for a list or a question.
    fn room(&self) -> f32 {
        self.high - AROUND
    }

    pub(super) fn menu(&self, m: &Menu, about: Option<&str>, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let n = m.shown().len();
        let is_table = m.table.is_some();
        let most = if is_table { TABLE } else { LIST };
        let sources = m.table.as_ref().map(|t| self.sources(t, n, cx));
        let columns = m.table.as_ref().map(|t| head_of(&l, t.sort));
        let rows = uniform_list(
            "choices",
            n,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let store = this.store.clone();
                store.with_state(|d| {
                    let Some(m) = &d.picking().menu else {
                        return Vec::new();
                    };
                    let shown = m.shown();
                    let items = range.filter_map(|i| Some((i, shown.get(i)?)));
                    items
                        .map(|(i, item)| match &item.row {
                            Some(r) => line_of(&this.look, i, i == m.at, item, r)
                                .on_click(this.does(Do::PickAt(i), cx))
                                .into_any_element(),
                            None => this
                                .choice(i, (i == m.at, m.works), item, cx)
                                .into_any_element(),
                        })
                        .collect()
                })
            }),
        )
        .track_scroll(&self.list)
        .h(px(ROW
            * n.min(most).min((self.room() / ROW) as usize).max(n.min(3))
                as f32))
        .mx_1();
        let head = (!m.title.is_empty()).then(|| {
            div()
                .h(px(38.))
                .px_3()
                .flex()
                .items_center()
                .gap_3()
                .text_size(px(13.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(m.title.clone()),
                )
                .when(m.sought.is_some(), |e| {
                    e.child(div().flex_1().child(Input::new(&self.seek)))
                })
        });
        let said = m.said().map(|s| format!("Said in it: {s}"));
        let words: Vec<_> = said
            .as_deref()
            .or(about)
            .into_iter()
            .chain(m.about.iter().map(String::as_str))
            .map(|a| plain_command(a).replace('\n', "↵"))
            .collect();
        self.card()
            // One that opens from the message box is no wider than it has to be.
            .when(!m.typed && m.any_levels(), |e| e.max_w(px(640.)))
            .when(!m.typed, |e| {
                let at_work = if m.works { "Picker AtWork" } else { "Picker" };
                e.key_context(at_work).track_focus(&self.picker)
            })
            .py_1()
            .children(head)
            .children(sources)
            .children(columns)
            .child(rows)
            .when(n == 0 && m.writes.is_empty() && !m.typed, |e| {
                e.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_size(px(13.))
                        .text_color(l.faint)
                        .child(m.says_empty()),
                )
            })
            // A table stays as high as it is from line to line.
            .when(!words.is_empty() || is_table, |e| {
                e.child(
                    div()
                        .mt_1()
                        .px_3()
                        .py_2()
                        .min_h(px(35.))
                        .border_t_1()
                        .border_color(l.line)
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(l.faint)
                        .children(words),
                )
            })
            .children(m.session_id().map(|id| self.id_line(id, cx)))
            .when(!m.typed && self.high >= LOW, |e| {
                e.child(self.key_line(m.keys()))
            })
            .into_any_element()
    }

    fn choice(
        &self,
        at: usize,
        (on, works): (bool, bool),
        item: &Item,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let l = self.look;
        // How hard a model thinks and how much it holds is set on its line, which shows that once it
        // is looked at.
        let set = |all: &[String], is: usize, id: &'static str, it: fn(usize, usize) -> Do| {
            if all.len() < 2 {
                return Vec::new();
            }
            let one = |(n, name): (usize, &String)| {
                pill_of(&l, (id, at * 16 + n), n == is, name)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.on_list(it(at, n), window, cx);
                    }))
                    .into_any_element()
            };
            all.iter().enumerate().map(one).collect()
        };
        let mut sets = set(&item.levels, item.level, "level", |at, level| {
            Do::SetLevel { at, level }
        });
        let sizes = set(&item.sizes, item.size, "size", |at, size| Do::SetSize {
            at,
            size,
        });
        if !sets.is_empty() && !sizes.is_empty() {
            let line = div().w(px(1.)).h(px(12.)).mx_1().my(px(3.)).bg(l.line);
            sets.push(line.into_any_element());
        }
        sets.extend(sizes);
        if works && !item.plain {
            let stop = pill_of(&l, ("stop-one", at), false, "Stop");
            let stop = stop.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.on_list(Do::StopOne(Some(at)), window, cx);
            }));
            sets.push(stop.into_any_element());
        }
        let kind = works.then(|| {
            div()
                .w(px(76.))
                .flex_none()
                .text_color(l.faint)
                .child(kind_of(item.group))
        });
        let levels = (!sets.is_empty()).then(|| {
            div()
                .absolute()
                .right(px(6.))
                .flex()
                .gap(px(2.))
                .pl_2()
                .bg(l.hover)
                .rounded(px(6.))
                .when(!on, |e| {
                    e.invisible().group_hover("choice", |s| s.visible())
                })
                .children(sets)
        });
        let (label, hint) = (&item.label, &item.hint);
        div()
            .id(("choice", at))
            .group("choice")
            .relative()
            .h(px(ROW))
            .w_full()
            .px_2()
            .flex()
            .items_center()
            .gap_4()
            .rounded(px(7.))
            .text_size(px(13.))
            .cursor_pointer()
            .when(on, |e| e.bg(l.hover))
            .hover(move |s| s.bg(l.hover))
            .on_click(self.does_once(Do::PickAt(at), cx))
            .children(kind)
            .child(
                div()
                    .min_w(px(150.))
                    .max_w(gpui::relative(0.62))
                    .flex_none()
                    .truncate()
                    .text_color(if on { l.accent } else { l.text })
                    .when(item.unread, |e| e.font_weight(FontWeight::SEMIBOLD))
                    .child(first_line(&plain_command(label), 300)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(l.faint)
                    .child(plain_command(hint).replace('\n', " ")),
            )
            .children(levels)
    }

    pub(super) fn question(
        &self,
        c: &Chat,
        q: &Asked,
        covers: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let more = c.questions.len() - 1;
        let who = q.agent.as_ref().and_then(|id| c.task_of(id));
        let on = if c.host.is_empty() {
            String::new()
        } else {
            short(&c.host).to_owned()
        };
        let head = q.title(&on);
        let (body, why, code) = match &q.subject {
            Subject::Permission { detail, why, .. } => {
                (plain_command(detail).into_owned(), why.as_str(), true)
            }
            Subject::Question { text, .. } => (text.clone(), "", false),
        };
        let at = usize::from(self.at_beside);
        let says = !body.is_empty();
        let area = ("asked", at as u64);
        self.marks.row(area, Row::default());
        let body = self.markable(area, Scroll::Nothing, self.marks.words(body), cx);
        let asking = &self.asking_at[at];
        let high = (self.room() - 100.).clamp(60., ASKED);
        if asking.at.borrow().0 != q.id {
            asking.body.set_offset(Point::default());
        }
        if *asking.at.borrow() != (q.id.clone(), c.answer_at) {
            asking.answers.scroll_to_item(c.answer_at);
            *asking.at.borrow_mut() = (q.id.clone(), c.answer_at);
        }
        let body = div()
            .id("asked-body")
            .flex_none()
            .max_h(px(high))
            .overflow_y_scroll()
            .track_scroll(&asking.body)
            .when(code, |e| {
                e.px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(l.ground)
                    .border_1()
                    .border_color(l.line)
                    .font_family(MONO)
                    .text_size(px(12.5))
                    .line_height(px(19.))
            })
            .child(body);
        let form = match &q.subject {
            Subject::Question { form, .. } => Some(form),
            Subject::Permission { .. } => None,
        };
        // What the agent wants to know is no warning.
        let tint = if form.is_some() { l.accent } else { l.warn };
        let marked = Some(c.answer_at);
        let scope = c.answers().iter().map(|a| a.scope).max().unwrap_or(0);
        let mut choices = q.choices(covers);
        // Where there is nothing to choose from, the message box is all it takes.
        if form.is_some() && choices.len() == 1 && choices[0].is_own() {
            choices.clear();
        }
        let (offers, at) = &self.offers[usize::from(self.at_beside)];
        if at.replace(c.answer_at) != c.answer_at {
            offers.scroll_to_item(c.answer_at);
        }
        let choices = choices.into_iter().enumerate().map(|(i, choice)| {
            let on = marked == Some(i);
            div()
                .id(("answer", i))
                .min_h(px(ROW))
                .px_2()
                .py(px(4.))
                .flex()
                .gap_2()
                .rounded(px(7.))
                .text_size(px(13.))
                .cursor_pointer()
                .when(on, |e| e.bg(l.hover))
                .hover(move |s| s.bg(l.hover))
                .on_click(self.does(Do::Answer(i), cx))
                .child(
                    div()
                        .mt(px(2.))
                        .size(px(18.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .border_1()
                        .text_size(px(11.))
                        .map(|e| match (choice.ticked, choice.key) {
                            (true, _) => e
                                .border_color(l.accent)
                                .bg(l.accent)
                                .text_color(l.on_accent)
                                .child("✓"),
                            (false, key) => e
                                .border_color(l.line)
                                .text_color(l.faint)
                                .children(key.map(|k| k.to_string())),
                        }),
                )
                .child(
                    // Where it is narrow, what an answer holds for goes on a line of its own.
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_x_3()
                        .child(
                            div()
                                .max_w_full()
                                .text_color(if on { tint } else { l.text })
                                .child(if on && c.amends() && !choice.is_own() {
                                    let words = format!(
                                        "{}{}",
                                        choice.with_words(),
                                        if c.draft().is_empty() {
                                            choice.asks_for()
                                        } else {
                                            "what you write"
                                        }
                                    );
                                    plain_command(&words).into_owned()
                                } else {
                                    plain_command(&choice.label).into_owned()
                                }),
                        )
                        .children(self.scopes(i, &choice, scope, cx))
                        .when(!choice.about.is_empty(), |e| {
                            e.child(div().max_w_full().text_color(l.faint).child(
                                if on && form.is_some() && choice.is_own() {
                                    "type it below".to_owned()
                                } else {
                                    choice.about.clone()
                                },
                            ))
                        }),
                )
        });
        self.card()
            .border_color(tint.opacity(0.55))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .gap_3()
                    .text_size(px(13.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tint)
                            .child(head),
                    )
                    .children(who.map(|w| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(l.faint)
                            .child(format!("for the sub-agent: {}", first_line(w, 80)))
                    }))
                    .when(more > 0, |e| {
                        e.child(
                            div()
                                .text_color(l.faint)
                                .child(format!("and {more} more after this")),
                        )
                    })
                    .when(asking.more, |e| {
                        e.child(div().flex_1()).child(
                            div()
                                .flex_none()
                                .text_color(l.warn)
                                .child("Scroll to see all of it"),
                        )
                    }),
            )
            .when(!why.is_empty(), |e| {
                e.child(
                    div()
                        .text_size(px(13.))
                        .text_color(l.quiet)
                        .child(why.to_owned()),
                )
            })
            .when(says, |e| e.child(body))
            .children(
                form.filter(|f| !(f.field().title.is_empty() && f.field().about.is_empty()))
                    .map(|f| self.asks(f, cx)),
            )
            .child(
                div()
                    .id("offers")
                    .max_h(px((self.room() - high).clamp(100., OFFERS)))
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&asking.answers)
                    .children(choices),
            )
            .children(form.filter(|f| !f.wrong.is_empty()).map(|f| {
                div()
                    .px_2()
                    .text_size(px(13.))
                    .text_color(l.warn)
                    .child(f.wrong.clone())
            }))
            .when(self.high >= LOW, |e| {
                e.child(self.key_line(c.answer_keys()))
            })
            // Only once it is laid out one knows whether all of it shows.
            .child(self.minds_more(cx))
            .into_any_element()
    }

    fn minds_more(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (at, me) = (usize::from(self.at_beside), cx.entity().downgrade());
        let body = self.asking_at[at].body.clone();
        let mind = move |_, _: &mut Window, cx: &mut App| {
            let more = body.max_offset().y > px(1.);
            let _ = me.update(cx, |this, cx| {
                if std::mem::replace(&mut this.asking_at[at].more, more) != more {
                    cx.notify();
                }
            });
        };
        canvas(mind, |_, (), _, _| {}).absolute().size_0()
    }

    /// The names of several questions, each to click on, and what the one in view asks.
    fn asks(&self, form: &Form, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let tabs = form.pages().enumerate().map(|(i, (name, answered))| {
            let on = i == form.at;
            div()
                .id(SharedString::from(format!("page-{i}")))
                .test_support()
                .max_w(px(220.))
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded(px(7.))
                .text_size(px(13.))
                .cursor_pointer()
                .map(|e| match on {
                    true => e
                        .bg(l.accent)
                        .text_color(l.on_accent)
                        .font_weight(FontWeight::MEDIUM),
                    false => e
                        .bg(l.hover)
                        .text_color(l.quiet)
                        .hover(move |s| s.text_color(l.text)),
                })
                .on_click(self.does(Do::GoToPage(i), cx))
                .when(answered, |e| {
                    let color = if on { l.on_accent } else { l.good };
                    e.child(div().flex_none().text_color(color).child("✓"))
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(plain_command(name).into_owned()),
                )
        });
        let tabs: Vec<_> = tabs.collect();
        let f = form.field();
        let takes = f.takes();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .when(form.has_pages(), |e| {
                e.child(div().pb_1().flex().flex_wrap().gap(px(6.)).children(tabs))
            })
            .when(!f.title.is_empty(), |e| {
                e.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x_3()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(plain_command(&f.title).into_owned()),
                        )
                        .child(div().text_color(l.faint).child(takes)),
                )
            })
            .when(!f.about.is_empty(), |e| {
                e.child(
                    div()
                        .text_color(l.quiet)
                        .child(plain_command(&f.about).into_owned()),
                )
            })
    }

    /// How long an answer can hold, each to click on.
    fn scopes(
        &self,
        at: usize,
        a: &Choice,
        scope: usize,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        if a.scopes.len() < 2 {
            let one = a.scopes.first()?.clone();
            return Some(div().text_color(l.faint).child(one).into_any_element());
        }
        let beside = self.at_beside;
        let all = a.scopes.iter().enumerate().map(|(n, name)| {
            pill_of(&l, ("scope", at * 16 + n), n == scope, name).on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let it = Do::SetScope { at, scope: n };
                    this.send(to(beside, it), window, cx);
                },
            ))
        });
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(2.))
                .children(all)
                .into_any_element(),
        )
    }

    /// What the keys do in a list or a question.
    fn key_line(&self, keys: Vec<(&'static str, &'static str)>) -> impl IntoElement + use<> {
        let l = self.look;
        let one = |(key, does): (&'static str, &'static str)| {
            div()
                .flex()
                .gap_1()
                .child(div().text_color(l.quiet).child(key))
                .child(does)
        };
        div()
            .px_3()
            .pt(px(4.))
            .pb(px(5.))
            .flex()
            .flex_wrap()
            .gap_x_4()
            .text_size(px(11.5))
            .text_color(l.faint)
            .children(keys.into_iter().map(one))
    }

    /// Does something with the list in view, wherever that is.
    pub(super) fn on_list(&mut self, it: Do, window: &mut Window, cx: &mut Context<Self>) {
        let beside = self.store.with_state(crate::desk::Desk::picks_beside);
        self.send(to(beside, it), window, cx);
    }
}

fn to(beside: bool, it: Do) -> Action {
    if beside {
        Action::DoBeside(it)
    } else {
        Action::Do(it)
    }
}

/// One of a few that stand in a line, which is the chosen one or not.
pub(super) fn pill_of(
    l: &Look,
    id: (&'static str, usize),
    is: bool,
    name: &str,
) -> gpui::Stateful<gpui::Div> {
    let l = *l;
    div()
        .id(id)
        .px(px(6.))
        .rounded(px(5.))
        .text_size(px(11.5))
        .line_height(px(18.))
        .cursor_pointer()
        .text_color(if is { l.accent } else { l.faint })
        .when(is, |e| e.bg(l.accent.opacity(0.14)))
        .hover(move |s| s.text_color(l.text).bg(l.line))
        .child(name.to_owned())
}

/// The model of a session and how hard it thinks, as short as people know it.
pub(super) fn model_of(c: &Chat) -> String {
    let id = if c.model.is_empty() {
        c.setting("model")
    } else {
        &c.model
    };
    if id.is_empty() {
        return "Copilot's choice".to_owned();
    }
    let named = |id: &str, effort: &str| {
        let gap = if effort.is_empty() { "" } else { " " };
        format!("{}{gap}{effort}", c.short_name(id))
    };
    let now = named(id, &c.effort);
    // One that was picked while the model works holds only once that is over.
    let next = &c.next;
    if next.model.is_none() && next.effort.is_none() {
        return now;
    }
    let kept = if next.model.is_some() { "" } else { &c.effort };
    let then = named(
        next.model.as_deref().unwrap_or(id),
        next.effort.as_deref().unwrap_or(kept),
    );
    format!("{now} → {then}, queued")
}

/// What kind of thing is at work, by the heading that it stands under elsewhere.
fn kind_of(group: &str) -> &'static str {
    match group {
        "Agents" => "Agent",
        "Running now" => "Running",
        "Scheduled" => "Later",
        _ => "Command",
    }
}

/// What goes on, its color and whether it moves.
fn state_of(c: &Chat, l: &Look) -> (String, Hsla, bool) {
    if c.gone {
        return ("The server is gone.".to_owned(), l.warn, false);
    }
    if let Some(t) = c.flashed() {
        return (t.to_owned(), l.accent, false);
    }
    if c.cut.is_some() && !c.host.is_empty() {
        // How far it is there meanwhile, nobody knows here.
        let on = short(&c.host);
        let text = format!("What you send goes once {on} is there again");
        return (text, l.quiet, false);
    }
    if !c.questions.is_empty() {
        return ("Waiting for you".to_owned(), l.warn, false);
    }
    if let Some(shell) = c.shell() {
        let sees = if shell.kept {
            "the model doesn't see it"
        } else {
            "shows it to the model"
        };
        let text = format!("Enter runs it as you, and {sees}. Esc leaves shell mode");
        return (text, l.kind, false);
    }
    if c.busy || c.compacting {
        let took = c.now.saturating_sub(c.since) / 1000 * 1000;
        let what = if c.compacting {
            "Summarizing"
        } else {
            "Working"
        };
        let time = duration(took).replace(".0s", "s");
        return (format!("{what} {time}"), l.quiet, true);
    }
    // The turn is over, and they aren't.
    if let Some(works) = c.still_at_work() {
        return (works, l.quiet, true);
    }
    if !c.session.is_empty() && !c.ready && !c.ended {
        return ("Starting the Copilot runtime".to_owned(), l.quiet, true);
    }
    if !c.schedules.is_empty() {
        return (format!("{} scheduled", c.schedules.len()), l.faint, false);
    }
    (String::new(), l.faint, false)
}
