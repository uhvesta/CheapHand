//! What stands beside the conversation, and the quiet lines over it.

use cheaphand_text::{count, plural};
use cheaphand_view::CallState;
use gpui::base::{Scrollbar, Textarea};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Focusable, FontWeight, SharedString, Window, div, list, px};

use super::{Shell, icon};
use crate::beside::{Beside, What, agents};
use crate::desk::{Action, Do};

/// A window must be this wide for two panes to stand side by side.
const TWO: f32 = 960.;

impl Shell {
    /// Whether the pane takes the place of the conversation, since both have no room.
    pub(super) fn alone(&self, window: &Window) -> bool {
        window.viewport_size().width < px(TWO)
    }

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
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.into()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(l.faint)
                            .child(about.into()),
                    )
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
            self.beside = (0, 0);
            return;
        };
        self.panes.entry(b.id).or_default().keep_step(&b.chat);
        if self.beside == (b.id, b.refill) {
            return;
        }
        let new = self.beside.0 != b.id;
        self.beside = (b.id, b.refill);
        let hint = match b.what {
            What::Side => "Ask about this session",
            What::Intent => "Say what you want",
            What::Agent(_) => "Message this sub-agent",
        };
        let draft = b.chat.draft().to_owned();
        self.words.update(cx, |m, cx| {
            m.set_placeholder(hint, window, cx);
            m.set_value(draft, window, cx);
        });
        let text = b.intent.clone();
        self.intent
            .update(cx, |m, cx| m.set_value(text, window, cx));
        if new {
            self.words.read(cx).focus_handle(cx).focus(window, cx);
        }
    }

    /// The second conversation, if there is one.
    pub(super) fn beside(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let entries = cx.processor(Self::entry_beside);
        store.with_state(|d| {
            let t = d.in_view();
            let b = t.beside.as_ref()?;
            let state = self.panes.entry(b.id).or_default().list.clone();
            let mut buttons = Vec::new();
            let (title, about) = match &b.what {
                What::Side => ("Side chat".to_owned(), "This session doesn't see it"),
                What::Intent => ("Intent".to_owned(), "This session sees it once you pin it"),
                What::Agent(call) => {
                    let all: Vec<_> = agents(&t.chat).collect();
                    let at = all.iter().position(|a| a.call == call).unwrap_or(0);
                    if all.len() > 1 {
                        let go = |back: bool| {
                            let n = all.len();
                            let to = (at + if back { n - 1 } else { 1 }) % n;
                            What::Agent(all[to].call.to_owned())
                        };
                        let of = format!("{} of {}", at + 1, all.len());
                        buttons.push(self.step("agent-before", true, go(true), cx));
                        buttons.push(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(l.quiet)
                                .child(of)
                                .into_any_element(),
                        );
                        buttons.push(self.step("agent-after", false, go(false), cx));
                    }
                    let task = all.get(at).map_or("", |a| a.task);
                    let about = match all.get(at).map(|a| a.state) {
                        Some(CallState::Running) => "",
                        Some(CallState::Asking) => "waits for you",
                        Some(CallState::Failed | CallState::Denied) => "failed",
                        _ => "done",
                    };
                    (cheaphand_text::first_line(task, 120), about)
                }
            };
            let bar = Scrollbar::vertical(&state).id("beside-bar");
            let talk = div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list(state, entries).size_full())
                .child(bar);
            let intent = (b.what == What::Intent && !b.intent.trim().is_empty())
                .then(|| self.draft_of_intent(b, cx));
            let inner = div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(talk)
                .children(intent)
                .child(self.words(b, cx));
            Some(
                self.pane(title, about, buttons, inner, cx)
                    .into_any_element(),
            )
        })
    }

    /// Goes to the sub-agent before or after.
    fn step(&self, id: &'static str, back: bool, to: What, cx: &Context<Self>) -> AnyElement {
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
            .on_click(self.sends(move || Action::Beside(Some(to.clone())), cx))
            .child(icon(name, 13.).text_color(l.quiet))
            .into_any_element()
    }

    /// The intent as it stands, which can be written in.
    fn draft_of_intent(&self, b: &Beside, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let tokens = b.intent.trim().len().div_ceil(4) as u64;
        div()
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
                    .child(
                        div()
                            .flex_1()
                            .child(format!("{} tokens, sent once", count(tokens))),
                    )
                    .child(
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
                            .child("Pin to this session"),
                    ),
            )
    }

    /// The box for a message to the second conversation.
    fn words(&self, b: &Beside, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let empty = b.chat.draft().trim().is_empty();
        let stops = b.chat.busy && empty;
        let (picture, it) = if stops {
            ("stop", Do::Stop)
        } else {
            ("arrow-up", Do::Submit { queue: false })
        };
        div()
            .key_context("Beside")
            .flex_none()
            .px(px(24.))
            .pb(px(18.))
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
                    .border_color(l.line)
                    .bg(if l.dark { l.raised } else { l.ground })
                    .shadow_sm()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py(px(3.))
                            .child(Textarea::new(&self.words)),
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
                            .on_click(self.sends(move || Action::DoBeside(it.clone()), cx))
                            .child(icon(picture, 16.).text_color(match () {
                                () if stops => l.text,
                                () if empty => l.faint,
                                () => l.on_accent,
                            })),
                    ),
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
                    .child(text)
            };
            if let Some(p) = &t.pull {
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
                        .when(p.newer > 0, |e| {
                            let n = plural(p.newer, "new commit");
                            e.child(div().flex_none().text_color(l.warn).child(n))
                                // TODO: fetch them, and open the review.
                                .child(word("pull-update", "Get them", || Action::Relist))
                        })
                        .child(word("pull-review", "Review", || Action::Relist))
                        .into_any_element(),
                );
            }
            let Some(i) = &t.intent else { return out };
            let row = line("intent-line")
                .cursor_pointer()
                .hover(move |s| s.bg(l.raised))
                .on_click(self.sends(|| Action::ShowIntent, cx))
                .when(i.open, |e| e.border_color(gpui::transparent_black()))
                .child(icon("pin", 14.).text_color(if i.pinned { l.accent } else { l.faint }))
                .child(div().flex_none().text_color(l.faint).child("Intent"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(!i.open, |e| e.child(i.line())),
                )
                .child(self.arrow(i.open));
            out.push(row.into_any_element());
            if i.open {
                out.push(self.intent_open(i, cx));
            }
            out
        })
    }

    fn intent_open(&self, i: &crate::beside::Intent, cx: &Context<Self>) -> AnyElement {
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
        let keep = if i.pinned {
            act(
                "unpin",
                "Unpin",
                "It still holds here, but isn't put back after compacting or given to sub-agents",
                Action::KeepIntent(false),
            )
        } else {
            act(
                "pin-again",
                "Pin",
                "Put it back after compacting, and give it to new children",
                Action::KeepIntent(true),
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
                    .child(format!("{} tokens, sent once", count(i.tokens()))),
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
                        Action::ClearIntent,
                    )),
            )
            .into_any_element()
    }
}
