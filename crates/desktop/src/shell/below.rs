//! What stands under the conversation: what goes on, a list or a question, and the message box.

use cheaphand_protocol::{AgentMode, GoalState, Permissions};
use cheaphand_text::{count, duration, first_line, plural};
use cheaphand_view::{Asked, Chat, Menu, Subject, plain_command};
use gpui::base::{Input, SelectableText, Textarea};
use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, Hsla, SharedString, Window, div, px, uniform_list};

use super::side::ROW;
use super::talk::WIDE;
use super::{Shell, icon};
use crate::desk::Do;
use crate::look::{Look, MONO};

/// Most lines of a list in view.
const LIST: usize = 9;
/// Messages that wait and show.
const QUEUE: usize = 3;
/// Most height of what a question is about.
const ASKED: f32 = 220.;

impl Shell {
    pub(super) fn below(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let store = self.store.clone();
        store.with_state(|d| {
            let c = &d.in_view().chat;
            let over = if let Some(m) = &c.menu {
                Some(self.menu(m, c.about_chosen(), cx))
            } else {
                // One of the sub-agent that is open stands with that one.
                let there = |q: &&Asked| {
                    let b = d.in_view().beside.as_ref();
                    b.is_none_or(|b| !b.chat.questions.iter().any(|o| o.id == q.id))
                };
                let q = c.questions.first().filter(there);
                q.map(|q| self.question(c, q, cx))
            };
            let queue = c.queue.iter().take(QUEUE).map(|q| {
                div()
                    .id(("next", q.id))
                    .h(px(26.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .child(div().text_color(l.faint).child("Next"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(l.quiet)
                            .child(first_line(&plain_command(&q.text), 300)),
                    )
                    .child(
                        div()
                            .id(("take-back", q.id))
                            .cursor_pointer()
                            .rounded(px(5.))
                            .p_1()
                            .hover(move |s| s.bg(l.hover))
                            .on_click(self.does(Do::Unqueue(q.id), cx))
                            .child(icon("x", 12.).text_color(l.faint)),
                    )
            });
            let more = c.queue.len().saturating_sub(QUEUE);
            let queue: Vec<_> = queue.collect();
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
                        .child(self.state(c))
                        .children(over)
                        .children(queue)
                        .when(more > 0, |e| {
                            e.child(
                                div()
                                    .px_3()
                                    .text_size(px(12.))
                                    .text_color(l.faint)
                                    .child(format!("and {more} more")),
                            )
                        })
                        .child(self.message_box(c, cx)),
                )
                .into_any_element()
        })
    }

    /// What goes on, in one line that always is there.
    fn state(&self, c: &Chat) -> impl IntoElement + use<> {
        let l = self.look;
        let (text, color, moves) = state_of(c, &l);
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
        let stops = c.busy && c.draft().is_empty() && c.questions.is_empty();
        let (picture, it, color) = if stops {
            ("stop", Do::Stop, l.text)
        } else {
            ("arrow-up", Do::Submit { queue: false }, l.on_accent)
        };
        let empty = c.draft().trim().is_empty() && !stops;
        let u = c.usage;
        let full = if u.compact_at > 0 {
            u.compact_at
        } else {
            u.limit
        };
        let near = full > 0 && u.context * 10 >= full * 9;
        let context = (u.limit > 0).then(|| {
            let color = if near { l.warn } else { l.faint };
            let text = format!("{} of {}", count(u.context), count(full));
            self.pill(
                "context",
                text.into(),
                color,
                Do::Slash("context".into()),
                cx,
            )
        });
        let mut model = c.model.clone();
        if !c.effort.is_empty() {
            model.push(' ');
            model.push_str(&c.effort);
        }
        let (mode, mode_color) = match c.mode {
            AgentMode::Chat => ("Chat", l.quiet),
            AgentMode::Plan => ("Plan", l.accent),
            AgentMode::Autopilot => ("Autopilot", l.accent),
        };
        let (runs, runs_color) = match c.permissions {
            Permissions::Ask => ("Asks first", l.quiet),
            Permissions::Edits => ("Edits run", l.accent),
            Permissions::Auto => ("Auto-approve", l.warn),
            Permissions::All => ("Everything runs", l.warn),
            Permissions::Never => ("Never asks", l.accent),
        };
        let goal = c.goal.as_ref().map(|g| {
            let text = if g.state == GoalState::Paused {
                "Goal paused".to_owned()
            } else {
                format!("Goal, turn {}", g.turns + 1)
            };
            self.pill("goal", text.into(), l.accent, Do::Slash("goal".into()), cx)
        });
        // What can wait shows once the hand is at the box; the commands show it too.
        let waits = |e: AnyElement| {
            div()
                .flex_none()
                .invisible()
                .group_hover("box", |s| s.visible())
                .child(e)
        };
        div()
            .id("box")
            .group("box")
            .rounded(px(12.))
            .border_1()
            .border_color(l.line)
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
                    .child(Textarea::new(&self.message)),
            )
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(self.pill(
                        "permissions",
                        runs.into(),
                        runs_color,
                        Do::Slash("permissions".into()),
                        cx,
                    ))
                    .map(|e| {
                        let slash = Do::Slash("mode".into());
                        let mode = self.pill("mode", mode.into(), mode_color, slash, cx);
                        let mode = mode.into_any_element();
                        if c.mode == AgentMode::Chat {
                            e.child(waits(mode))
                        } else {
                            e.child(mode)
                        }
                    })
                    .children(goal)
                    .child(div().flex_1())
                    .children(context.map(|c| {
                        let c = c.into_any_element();
                        if near { c } else { waits(c).into_any_element() }
                    }))
                    .when(!model.is_empty(), |e| {
                        let slash = Do::Slash("model".into());
                        let model = self.pill("model", model.into(), l.quiet, slash, cx);
                        e.child(waits(model.into_any_element()))
                    })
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
                            .on_click(self.does(it, cx))
                            .child(icon(picture, 16.).text_color(if empty {
                                l.faint
                            } else {
                                color
                            })),
                    ),
            )
    }

    fn pill(
        &self,
        id: &'static str,
        text: SharedString,
        color: Hsla,
        it: Do,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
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
            .child(text)
    }

    // ------------------------------------------------------------ over the message box

    /// What a list or a question stands in.
    fn card(&self) -> gpui::Div {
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

    fn menu(&self, m: &Menu, about: Option<&str>, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let n = m.shown().len();
        let rows = uniform_list(
            "choices",
            n,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let store = this.store.clone();
                store.with_state(|d| {
                    let Some(m) = &d.in_view().chat.menu else {
                        return Vec::new();
                    };
                    let shown = m.shown();
                    let items = range.filter_map(|i| Some((i, shown.get(i)?)));
                    items
                        .map(|(i, item)| this.choice(i, i == m.at, &item.label, &item.hint, cx))
                        .collect()
                })
            }),
        )
        .track_scroll(&self.list)
        .h(px(ROW * n.min(LIST) as f32))
        .mx_1();
        let head = (!m.title.is_empty()).then(|| {
            div()
                .h(px(38.))
                .px_3()
                .flex()
                .items_center()
                .gap_3()
                .text_size(px(13.))
                .child(div().font_weight(FontWeight::MEDIUM).child(m.title.clone()))
                .when(m.sought.is_some(), |e| {
                    e.child(div().flex_1().child(Input::new(&self.seek)))
                })
        });
        let words: Vec<_> = about
            .into_iter()
            .chain(m.about.iter().map(String::as_str))
            .map(|a| plain_command(a).replace('\n', "↵"))
            .collect();
        self.card()
            .when(!m.typed, |e| {
                e.key_context("Picker").track_focus(&self.picker)
            })
            .py_1()
            .children(head)
            .child(rows)
            .when(n == 0, |e| {
                e.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_size(px(13.))
                        .text_color(l.faint)
                        .child("Nothing fits."),
                )
            })
            .when(!words.is_empty(), |e| {
                e.child(
                    div()
                        .mt_1()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(l.line)
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(l.faint)
                        .children(words),
                )
            })
            .into_any_element()
    }

    fn choice(
        &self,
        at: usize,
        on: bool,
        label: &str,
        hint: &str,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let l = self.look;
        div()
            .id(("choice", at))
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
            .on_click(self.does(Do::PickAt(at), cx))
            .child(
                div()
                    .min_w(px(150.))
                    .max_w(gpui::relative(0.62))
                    .flex_none()
                    .truncate()
                    .text_color(if on { l.accent } else { l.text })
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
    }

    pub(super) fn question(&self, c: &Chat, q: &Asked, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let more = c.questions.len() - 1;
        let who = q.agent.as_ref().and_then(|id| c.task_of(id));
        let (head, body, why, code) = match &q.subject {
            Subject::Permission {
                tool, detail, why, ..
            } => {
                let head = if tool == "sign-in" {
                    "Allow this?".to_owned()
                } else {
                    format!("Run {tool}?")
                };
                (head, plain_command(detail).into_owned(), why.as_str(), true)
            }
            Subject::Question { text, .. } => {
                ("A question for you".to_owned(), text.clone(), "", false)
            }
        };
        let body = SelectableText::new("asked", body);
        let body = div()
            .id("asked-body")
            .max_h(px(ASKED))
            .overflow_y_scroll()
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
        let choices = q.choices().into_iter().enumerate().map(|(i, choice)| {
            let on = i == c.answer_at;
            div()
                .id(("answer", i))
                .min_h(px(ROW))
                .px_2()
                .py(px(4.))
                .flex()
                .gap_3()
                .rounded(px(7.))
                .text_size(px(13.))
                .cursor_pointer()
                .when(on, |e| e.bg(l.hover))
                .hover(move |s| s.bg(l.hover))
                .on_click(self.does(Do::Answer(i), cx))
                .child(
                    div()
                        .min_w_0()
                        .text_color(if on { l.warn } else { l.text })
                        .child(plain_command(&choice.label).into_owned()),
                )
                .child(div().text_color(l.faint).child(choice.about.clone()))
        });
        self.card()
            .border_color(l.warn.opacity(0.55))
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
                            .text_color(l.warn)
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
            .child(body)
            .child(div().flex().flex_col().children(choices))
            .into_any_element()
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
    if !c.questions.is_empty() {
        return ("Waiting for you".to_owned(), l.warn, false);
    }
    if c.busy {
        let took = c.now.saturating_sub(c.since) / 1000 * 1000;
        let what = if c.compacting {
            "Summarizing"
        } else {
            "Working"
        };
        let agents = match c.agents_at_work() {
            0 => String::new(),
            n => format!(", {}", plural(n, "agent")),
        };
        let time = duration(took).replace(".0s", "s");
        return (format!("{what} {time}{agents}"), l.quiet, true);
    }
    if !c.session.is_empty() && !c.ready && !c.ended {
        return ("Starting the Copilot runtime".to_owned(), l.quiet, true);
    }
    if !c.tasks.is_empty() {
        let text = format!("{} in the background", plural(c.tasks.len(), "command"));
        return (text, l.faint, false);
    }
    if !c.schedules.is_empty() {
        return (format!("{} scheduled", c.schedules.len()), l.faint, false);
    }
    (String::new(), l.faint, false)
}
