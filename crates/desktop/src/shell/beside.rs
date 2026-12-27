//! What stands beside the conversation, and the quiet lines over it.

use crate::look::px;
use cheaphand_protocol::{IntentState, IntentTo};
use cheaphand_text::count;
use cheaphand_view::Intent;
use gpui::base::{Scrollbar, Textarea};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Focusable, FontWeight, SharedString, Window, div, list};

use super::copying::talk_area;
use super::reach::Reach as _;
use super::{Shell, icon, once};
use crate::beside::{Beside, Stands, What};
use crate::desk::{Action, Do, Talk};
use crate::marks::Scroll;

impl Shell {
    #[allow(
        dead_code,
        reason = "the panes for pairing and the review come here too"
    )]
    /// The pane beside the conversation. All that opens there stands in one: its head has a title,
    /// what there is to say of it, its own buttons, and the one that closes it.
    pub(super) fn pane(
        &self,
        title: impl Into<SharedString>,
        about: impl Into<SharedString>,
        buttons: Vec<AnyElement>,
        inner: impl IntoElement,
        cx: &Context<Self>,
    ) -> gpui::Div {
        self.pane_under(None, title, about, buttons, inner, cx)
    }

    /// The same with the way up from it before its title.
    fn pane_under(
        &self,
        path: Option<AnyElement>,
        title: impl Into<SharedString>,
        about: impl Into<SharedString>,
        buttons: Vec<AnyElement>,
        inner: impl IntoElement,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let l = self.look;
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(l.line)
            .child(
                div()
                    .h(px(40.))
                    .pl(px(24.))
                    .pr_2()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .children(path)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.into()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(l.faint)
                            .child(about.into()),
                    )
                    .child(div().flex_1())
                    .children(buttons)
                    .child(self.button("close-beside", "x", false, cx, || Action::Beside(None))),
            )
            .child(inner)
    }

    /// Fills the boxes of the pane when what is in them came from elsewhere.
    pub(super) fn mind_beside(
        &mut self,
        b: Option<&Beside>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(b) = b else {
            if std::mem::take(&mut self.beside) != (0, 0) {
                self.write_on(window, cx);
            }
            return;
        };
        self.panes.entry(b.id).or_default().keep_step(&b.chat);
        let hint = match b.what {
            What::Side => "Ask about this session",
            What::Intent => "Ask, or say what you're after",
            What::Kind(_) => "Ask here",
            What::Agent(_) => "Message this sub-agent",
        };
        let hint = super::pasting::hint_of(&b.chat, hint);
        if self.words_are_for != hint {
            self.words_are_for.clone_from(&hint);
            self.words
                .update(cx, |m, cx| m.set_placeholder(hint, window, cx));
        }
        if self.beside == (b.id, b.refill) {
            return;
        }
        let new = self.beside.0 != b.id;
        self.beside = (b.id, b.refill);
        self.fill_box(true, &b.chat, window, cx);
        let text = b.intent.clone();
        self.intent
            .update(cx, |m, cx| m.set_value(text, window, cx));
        if new {
            self.words.read(cx).focus_handle(cx).focus(window, cx);
        }
    }

    /// The second conversation, if there is one.
    pub(super) fn beside(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let entries = cx.processor(Self::entry_beside);
        store.with_state(|d| {
            let t = d.in_view();
            let b = t.beside.as_ref()?;
            let state = self.panes.entry(b.id).or_default().list.clone();
            self.mind_opened(b.id, window, cx);
            let mut buttons = Vec::new();
            let mut path = None;
            let (title, about) = match &b.what {
                What::Side => ("Side chat".to_owned(), "This session doesn't see it"),
                What::Intent => ("Intent".to_owned(), "This session sees it once you pin it"),
                What::Kind(s) => (s.title(), "This session doesn't see it"),
                What::Agent(call) => {
                    let k = t.kid(call)?;
                    let above = k.above.as_deref();
                    let all: Vec<_> = t.beside_it(k).collect();
                    let at = all.iter().position(|a| a.call == *call).unwrap_or(0);
                    if let Some(up) = above.and_then(|a| t.kid(a)) {
                        path = Some(self.way_up(&up.call, &up.task, cx));
                    }
                    if all.len() > 1 {
                        let of = format!("{} of {}", at + 1, all.len());
                        buttons.push(self.step("agent-before", true, cx));
                        buttons.push(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(l.quiet)
                                .child(of)
                                .into_any_element(),
                        );
                        buttons.push(self.step("agent-after", false, cx));
                    }
                    let about = match t.stands(k) {
                        Stands::Works => "",
                        Stands::Asks => "waits for you",
                        Stands::Done => "done",
                    };
                    (cheaphand_text::first_line(&k.task, 120), about)
                }
            };
            let agent = matches!(b.what, What::Agent(_));
            let earlier = b.chat.earlier().count();
            if !agent && earlier > 0 {
                buttons.push(self.earlier(earlier, b.chat.menu.is_some(), cx));
            }
            self.at_beside = true;
            // A sub-agent works where its session does, and knows less of that place.
            let covers = match b.what {
                What::Agent(_) => t.chat.covers(),
                _ => b.chat.covers(),
            };
            let asked = b.chat.questions.first();
            let asked = asked.map(|q| self.question(&b.chat, q, &covers, cx));
            let menu = b.chat.menu.as_ref().filter(|_| b.picks());
            let menu = menu.map(|m| self.menu(m, b.chat.about_chosen(), cx));
            let below = self.words(t, b, cx);
            let reads_on = self.reads_on(b.id, cx);
            self.at_beside = false;
            let menu = menu.map(|m| div().flex_none().px(px(24.)).child(m));
            let asked = asked.map(|q| div().flex_none().px(px(24.)).child(q));
            let bar = Scrollbar::vertical(&state).id("beside-bar");
            let talk = div()
                .relative()
                .flex_1()
                .min_h_0()
                .on_scroll(reads_on)
                .child(self.markable(
                    talk_area(b.id),
                    Scroll::List(state.clone()),
                    list(state, entries).size_full(),
                    cx,
                ))
                .children(self.head(b.id, &b.chat, true, cx))
                .child(bar);
            // What it has to say for a moment, or while it can't be asked anything.
            let says = b.chat.flashed().is_some() || b.chat.compacting;
            let state = says.then(|| div().flex_none().px(px(24.)).child(self.state(&b.chat, cx)));
            let intent = (b.what == What::Intent).then(|| self.draft_of_intent(b, cx));
            let inner = div()
                // Its entries have the same numbers as those of the session.
                .id("inside-beside")
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(talk)
                .children(intent)
                .children(asked)
                .children(menu)
                .children(state)
                .child(below);
            Some(
                self.pane_under(path, title, about, buttons, inner, cx)
                    .into_any_element(),
            )
        })
    }

    /// Shows the chats that were here before, or puts the list away.
    fn earlier(&self, n: usize, open: bool, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let it = move || {
            Action::DoBeside(if open {
                Do::CloseMenu
            } else {
                Do::Slash("resume".to_owned())
            })
        };
        div()
            .id("earlier")
            .h(px(24.))
            .px_2()
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(6.))
            .text_size(px(12.))
            .text_color(l.quiet)
            .cursor_pointer()
            .hover(move |s| s.bg(l.hover))
            .on_click(self.sends(it, cx))
            .reach(&l)
            .child(format!("{n} earlier"))
            .into_any_element()
    }

    /// The sub-agent that started the one that is open.
    fn way_up(&self, call: &str, task: &str, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let call = call.to_owned();
        let to = move || Action::Beside(Some(What::Agent(call.clone())));
        div()
            .id("way-up")
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .text_color(l.quiet)
            .cursor_pointer()
            .hover(move |s| s.text_color(l.text))
            .on_click(self.sends(to, cx))
            .reach(&l)
            .child(
                div()
                    .max_w(px(130.))
                    .truncate()
                    .child(cheaphand_text::first_line(task, 80)),
            )
            .child(icon("chevron-right", 11.).text_color(l.faint))
            .into_any_element()
    }

    /// Goes to the sub-agent before or after.
    fn step(&self, id: &'static str, back: bool, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let name = if back {
            "chevron-left"
        } else {
            "chevron-right"
        };
        div()
            .id(id)
            .size(px(22.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(l.hover))
            .on_click(self.sends(move || Action::NextTo { back }, cx))
            .reach(&l)
            .child(icon(name, 13.).text_color(l.quiet))
            .into_any_element()
    }

    /// The button that makes a spec of what was said.
    pub(super) fn make_button(&self, name: &'static str) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        div()
            .id("make-intent")
            .h(px(26.))
            .px(px(10.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(7.))
            .border_1()
            .border_color(l.line)
            .text_size(px(12.))
            .text_color(l.quiet)
            .cursor_pointer()
            .hover(move |s| s.bg(l.hover).text_color(l.text))
            .reach(&l)
            .child(name)
    }

    /// The intent as it stands, which can be written in. While there is none, only the ways to one
    /// show, and the room is for the conversation.
    fn draft_of_intent(&self, b: &Beside, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let empty = b.intent.trim().is_empty();
        // It is made of what was said, and one at a time.
        let make = |name: &'static str| {
            (b.chat.has_talk() && !b.chat.busy).then(|| {
                self.make_button(name)
                    .on_click(self.sends(|| Action::MakeIntent, cx))
            })
        };
        if empty && !b.by_hand {
            return div()
                .mx(px(24.))
                .mb_2()
                .flex_none()
                .flex()
                .items_center()
                .gap_4()
                .children(make("Make the intent spec"))
                .child(
                    div()
                        .id("write-intent")
                        .px_2()
                        .mx(px(-8.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .text_color(l.faint)
                        .cursor_pointer()
                        .hover(move |s| s.bg(l.hover).text_color(l.quiet))
                        .on_click(cx.listener(|this, _: &gpui::ClickEvent, window, cx| {
                            this.send(Action::WriteIntent, window, cx);
                            this.intent.read(cx).focus_handle(cx).focus(window, cx);
                        }))
                        .reach(&l)
                        .child("Write it yourself"),
                )
                .into_any_element();
        }
        let about = match Intent::tokens_of(&b.intent) {
            0 => "Write what you want here".to_owned(),
            n => format!("{} tokens, sent once", count(n)),
        };
        div()
            .key_context("Intent")
            .mx(px(24.))
            .mb_3()
            .flex_none()
            .rounded(px(12.))
            .border_1()
            .border_color(l.accent.opacity(0.45))
            .bg(if l.dark { l.raised } else { l.ground })
            .child(
                div()
                    .px(px(14.))
                    .pt(px(10.))
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .child(Textarea::new(&self.intent)),
            )
            .child(
                div()
                    .px(px(14.))
                    .pt_1()
                    .pb(px(10.))
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_size(px(12.))
                    .text_color(l.faint)
                    .child(div().flex_1().child(about))
                    .children(make(if empty { "Make it" } else { "Update" }))
                    .children((!empty).then(|| {
                        div()
                            .id("pin-intent")
                            .h(px(26.))
                            .px_3()
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .bg(l.accent)
                            .text_color(l.on_accent)
                            .font_weight(FontWeight::MEDIUM)
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_click(self.sends(|| Action::PinIntent, cx))
                            .reach_on(l.on_accent)
                            .child("Pin to this session")
                    })),
            )
            .into_any_element()
    }

    /// The box for a message to the second conversation.
    fn words(&mut self, t: &Talk, b: &Beside, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        // A sub-agent works as the session does that it belongs to, or as its own settings say;
        // any other conversation has its own model and permissions.
        let how = if matches!(b.what, What::Agent(_)) {
            let c = if b.chat.model.is_empty() {
                &t.chat
            } else {
                &b.chat
            };
            div()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .text_color(l.faint)
                .child(super::below::model_of(c))
                .into_any_element()
        } else {
            self.how_it_runs(&b.chat, cx).into_any_element()
        };
        let card = self.paste_card(&b.chat, true, cx);
        let line = self.waiting(&b.chat, cx);
        let empty = b.chat.is_blank();
        let shell = b.chat.shell();
        let stops = (b.chat.busy || b.chat.compacting) && empty && b.chat.questions.is_empty();
        let (picture, it) = if stops {
            ("stop", Do::Stop)
        } else {
            ("arrow-up", Do::Submit { queue: false })
        };
        let agent = matches!(b.what, What::Agent(_));
        let mode = shell.map(|s| {
            div()
                .flex_none()
                .px_2()
                .text_size(px(12.))
                .text_color(l.kind)
                .child(format!("{}, Esc leaves", s.label()))
        });
        let keys = agent.then(|| {
            div()
                .pt(px(6.))
                .px_1()
                .flex()
                .gap_4()
                .text_size(px(11.5))
                .text_color(l.faint)
                .child("Esc back")
                .child(super::keys("[  ]", "before, after"))
                .child(super::keys("Shift A", "all"))
        });
        Self::takes_pastes(div(), cx)
            .key_context("Beside")
            .flex_none()
            .px(px(24.))
            .pb(px(8.))
            .children(card)
            .children(line)
            .child(
                div()
                    .pl(px(14.))
                    .pr_2()
                    .py_2()
                    .flex()
                    .items_end()
                    .gap_2()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if shell.is_some() { l.kind } else { l.line })
                    .bg(if l.dark { l.raised } else { l.ground })
                    .shadow_sm()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py(px(3.))
                            .child(self.writing(true, cx)),
                    )
                    .child(
                        div()
                            .id("send-beside")
                            .size(px(28.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .bg(match () {
                                () if stops => l.hover,
                                () if empty => l.line,
                                () => l.accent,
                            })
                            .on_click(once(self.sends(move || Action::DoBeside(it.clone()), cx)))
                            .reach_on(l.on_accent)
                            .child(icon(picture, 16.).text_color(match () {
                                () if stops => l.text,
                                () if empty => l.faint,
                                () => l.on_accent,
                            })),
                    ),
            )
            .child(
                div()
                    .id("how-beside")
                    .flex()
                    .items_center()
                    .when(!agent, |e| e.pt(px(4.)))
                    .children(keys)
                    .children(mode)
                    .when(agent, |e| e.child(div().flex_1()))
                    .child(div().when(agent, |e| e.pt(px(6.))).child(how)),
            )
    }

    // ------------------------------------------------------------ lines over the conversation

    /// What holds for the whole conversation, a line each: the pull request that it is about, and
    /// what is wanted.
    pub(super) fn over(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        store.with_state(|d| {
            let t = d.in_view();
            let mut out = Vec::new();
            let line = |id: &'static str| {
                div()
                    .id(id)
                    .h(px(34.))
                    .px(px(24.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.5))
                    .border_b_1()
                    .border_color(l.line)
            };
            let word = |id: &'static str, text: &'static str, a: fn() -> Action| {
                div()
                    .id(id)
                    .flex_none()
                    .text_color(l.accent)
                    .cursor_pointer()
                    .on_click(self.sends(a, cx))
                    .reach(&l)
                    .child(text)
            };
            if let Some(p) = &t.chat.pull {
                out.push(
                    line("pull-line")
                        .child(icon("pull", 14.).text_color(l.good))
                        .child(
                            div()
                                .flex_none()
                                .font_weight(FontWeight::MEDIUM)
                                .child(p.name.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(l.quiet)
                                .child(p.title.clone()),
                        )
                        .when(!matches!(p.state.as_str(), "" | "Open"), |e| {
                            let state = p.state.clone();
                            e.child(div().flex_none().text_color(l.faint).child(state))
                        })
                        .when(!p.news().is_empty(), |e| {
                            let get = || Action::Do(Do::Slash("pr update".to_owned()));
                            let n = div().flex_none().text_color(l.warn).child(p.news());
                            e.child(n).child(word("pull-update", "Get them", get))
                        })
                        .child(word("pull-review", "Review", || Action::PullChanges))
                        .into_any_element(),
                );
            }
            let quiet = |what: &'static str| div().flex_none().text_color(l.faint).child(what);
            if t.intent_waits() && t.beside.is_none() {
                let text = Intent::line_of(&t.chat.intent.draft);
                out.push(
                    line("intent-draft")
                        .cursor_pointer()
                        .hover(move |s| s.bg(l.raised))
                        .on_click(self.sends(|| Action::Beside(Some(What::Intent)), cx))
                        .reach(&l)
                        .child(icon("pin", 14.).text_color(l.faint))
                        .child(quiet("Intent, not pinned yet"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(l.quiet)
                                .child(text),
                        )
                        .child(self.arrow(false))
                        .into_any_element(),
                );
            }
            let i = &t.chat.intent;
            if i.state == IntentState::Cleared {
                out.push(
                    line("intent-cleared")
                        .child(quiet("The intent no longer holds."))
                        .child(word("intent-undo", "Undo", || {
                            Action::Intent(IntentTo::Back)
                        }))
                        .child(div().flex_1())
                        .child(self.button("intent-gone", "x", false, cx, || {
                            Action::Intent(IntentTo::Clear)
                        }))
                        .into_any_element(),
                );
                return out;
            }
            if !i.holds() {
                return out;
            }
            let (pinned, open) = (i.state == IntentState::Pinned, t.intent_open);
            let row = line("intent-line")
                .cursor_pointer()
                .hover(move |s| s.bg(l.raised))
                .on_click(self.sends(|| Action::ShowIntent, cx))
                .reach(&l)
                .when(open, |e| e.border_color(gpui::transparent_black()))
                .child(icon("pin", 14.).text_color(if pinned { l.accent } else { l.faint }))
                .child(quiet(if pinned {
                    "Intent"
                } else {
                    "Intent, not pinned"
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(!open, |e| e.child(Intent::line_of(&i.text))),
                )
                .children((!i.draft.is_empty()).then(|| quiet("a newer one isn't pinned")))
                .child(self.arrow(open));
            out.push(row.into_any_element());
            if open {
                out.push(self.intent_open(i, cx));
            }
            out
        })
    }

    fn intent_open(&self, i: &Intent, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let act = |id: &'static str, word: &'static str, about: &'static str, a: Action| {
            let click = self.sends(move || a.clone(), cx);
            div()
                .id(id)
                .px_2()
                .py(px(5.))
                .flex()
                .items_center()
                .gap_3()
                .rounded(px(7.))
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .on_click(click)
                .reach(&l)
                .child(
                    div()
                        .w(px(48.))
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM)
                        .child(word),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(l.faint)
                        .child(about),
                )
        };
        let keep = if i.state == IntentState::Pinned {
            act(
                "unpin",
                "Unpin",
                "It still holds here, but isn't put back after compacting or given to sub-agents",
                Action::Intent(IntentTo::Unpin),
            )
        } else {
            act(
                "pin-again",
                "Pin",
                "Put it back after compacting, and give it to sub-agents",
                Action::Intent(IntentTo::Pin),
            )
        };
        let lines = i.text.lines().map(|t| {
            let (head, rest) = match t.split_once(": ") {
                Some((h, r)) if h.len() < 16 => (h, r),
                _ => ("", t),
            };
            div()
                .flex()
                .gap_3()
                .child(
                    div()
                        .w(px(92.))
                        .flex_none()
                        .text_color(l.faint)
                        .child(head.to_owned()),
                )
                .child(div().flex_1().min_w_0().child(rest.to_owned()))
        });
        div()
            .flex_none()
            .px(px(24.))
            .pt_1()
            .pb_3()
            .border_b_1()
            .border_color(l.line)
            .text_size(px(13.))
            .line_height(px(20.))
            .flex()
            .flex_col()
            .gap_1()
            .children(lines)
            .child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(l.faint)
                    .child(format!(
                        "{} tokens, sent once",
                        count(Intent::tokens_of(&i.text))
                    )),
            )
            .child(
                div()
                    .mx(px(-8.))
                    .text_size(px(12.5))
                    .child(act(
                        "edit-intent",
                        "Edit",
                        "Go on working it out beside the conversation",
                        Action::Beside(Some(What::Intent)),
                    ))
                    .child(keep)
                    .child(act(
                        "clear-intent",
                        "Clear",
                        "Tell the agent that it no longer holds",
                        Action::Intent(IntentTo::Clear),
                    )),
            )
            .into_any_element()
    }
}
