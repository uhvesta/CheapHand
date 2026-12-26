//! The inbox and the line for the agents over the sessions, and what the pages about intents share.

use cheaphand_view::intents::{AT_ONCE, IntentAsk, Mark, run_line, title_of};
use gpui::base::input::{InputEvent, TextareaState};
use gpui::base::text::TextViewState;
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, ElementId, Entity, FocusHandle, Focusable, FontWeight, Hsla,
    KeyDownEvent, SharedString, Subscription, Window, div,
};

use super::reach::Reach as _;
use super::side::ROW;
use super::{Shell, icon, once};
use crate::desk::{Action, Desk};
use crate::intents::{Deed, Key};
use crate::look::{Look, px};

/// The boxes for an intent and for an answer in the inbox, and what they were last filled for.
pub(super) struct Boxes {
    pub text: Entity<TextareaState>,
    pub reply: Entity<TextareaState>,
    /// The instructions of a session, and which session that is while they are written.
    pub prompt: Entity<TextareaState>,
    pub instructs: String,
    /// The session whose intent is written, or empty.
    edits: String,
    entry: Option<Key>,
    /// Answers that were begun and not given.
    begun: Vec<(Key, String)>,
    inbox: bool,
    /// What the message box is for.
    hint: &'static str,
    to_tree: u64,
    /// The words of the entry that is in view, laid out.
    pub said: Option<(String, Entity<TextViewState>)>,
    /// What has the keys on a page that has no box in use.
    pub focus: FocusHandle,
    pub scroll: gpui::ScrollHandle,
    /// There is more of the entry below what shows.
    pub more: bool,
    _subscriptions: Vec<Subscription>,
}

impl Boxes {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let text = |hint: &'static str, window: &mut Window, cx: &mut Context<Shell>| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, 24)
                    .placeholder(hint)
            })
        };
        let intent = text("What is true once it is done", window, cx);
        let subscriptions =
            vec![
                cx.subscribe_in(&intent, window, |this, _, e: &InputEvent, window, cx| {
                    if matches!(e, InputEvent::Change) {
                        this.intent_written(window, cx);
                    }
                }),
            ];
        Self {
            text: intent,
            reply: text("Your answer", window, cx),
            prompt: text("What holds for its agent alone", window, cx),
            instructs: String::new(),
            edits: String::new(),
            entry: None,
            begun: Vec::new(),
            inbox: false,
            hint: "",
            to_tree: 0,
            said: None,
            focus: cx.focus_handle().tab_stop(true),
            scroll: gpui::ScrollHandle::new(),
            more: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn has_keys(&self, window: &Window, cx: &gpui::App) -> bool {
        let texts = [&self.text, &self.reply, &self.prompt].map(|b| b.read(cx).focus_handle(cx));
        texts.iter().any(|f| f.is_focused(window))
    }
}

/// The color of a mark's word.
pub(super) const fn color_of_mark(m: Mark, l: &Look) -> Hsla {
    match m {
        Mark::Chat | Mark::Draft | Mark::Ready => l.quiet,
        Mark::Busy | Mark::Working => l.accent,
        Mark::NeedsYou => l.warn,
        Mark::Done => l.good,
    }
}

/// The sign before a session, in the color `on` where the line is picked.
pub(super) fn mark(m: Mark, on: Option<Hsla>, l: &Look) -> gpui::Div {
    let color = on.unwrap_or_else(|| color_of_mark(m, l));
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
        Mark::Chat => ring,
        Mark::Busy => ring.child(dot(8.)),
        Mark::Draft => ring.child(dot(6.)),
        Mark::Ready => thin(ring),
        // Half of it is full.
        Mark::Working => {
            let half = div().ml(px(4.5)).w(px(4.5)).h(px(9.));
            thin(ring).child(half.rounded_r(px(4.5)).bg(color))
        }
        Mark::NeedsYou => ring
            .bg(color)
            .text_size(px(11.))
            .line_height(px(16.))
            .font_weight(FontWeight::BOLD)
            .text_color(ink)
            .child("?"),
        Mark::Done => ring.bg(color).child(icon("check", 11.).text_color(ink)),
    }
}

/// A word in a ring of its own.
pub(super) fn chip(text: &'static str, color: Hsla, line: Hsla) -> gpui::Div {
    div()
        .flex_none()
        .px(px(5.))
        .rounded_full()
        .border_1()
        .border_color(line)
        .text_size(px(10.5))
        .line_height(px(16.))
        .text_color(color)
        .child(text)
}

impl Shell {
    pub(super) fn deed(&mut self, it: Deed, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Action::Intents(it), window, cx);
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
        let it = Deed::Say(Box::new(it));
        self.push(id, word, main)
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                // What a double click hits the second time is another button by then.
                if e.click_count() < 2 {
                    this.deed(it.clone(), window, cx);
                }
            }))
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
            .on_click(self.sends(move || Action::Intents(it.clone()), cx))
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
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if e.click_count() < 2 {
                    this.deed(it.clone(), window, cx);
                }
            }))
            .reach(&l)
            .child(icon(picture, 13.).text_color(l.accent))
            .child(word)
    }

    fn intent_written(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.plan.text.read(cx).value().to_string();
        let id = self.plan.edits.clone();
        // It may have been filled, and not written in.
        let known = self
            .store
            .with_state(|d| d.plan.of(&id).is_none_or(|i| i.text == text));
        if !known {
            self.deed(Deed::Write { id, text }, window, cx);
        }
    }

    /// Fills the boxes when what is in them came from elsewhere, and gives the keys to a page that
    /// opens.
    pub(super) fn mind_plan(&mut self, d: &Desk, window: &mut Window, cx: &mut Context<Self>) {
        let p = &d.plan;
        let i = d.intent_in_view();
        let hint = match i {
            None => "Ask for something, or / for commands",
            Some(i) if i.needs_intent() => "Ask, or say what you're after",
            Some(i) if i.draft => "Say what to change",
            Some(_) => "Steer its agent",
        };
        if self.plan.hint != hint {
            self.plan.hint = hint;
            self.message
                .update(cx, |m, cx| m.set_placeholder(hint, window, cx));
        }
        if !self.plan.instructs.is_empty() && self.plan.instructs != d.in_view().chat.session {
            cx.defer_in(window, |this, window, cx| this.keep_prompt(window, cx));
        }
        let edits = i.filter(|i| p.edits == i.id);
        let now = edits.map_or("", |i| &i.id);
        let turned = self.plan.edits != now;
        now.clone_into(&mut self.plan.edits);
        if let Some(i) = edits
            && self.plan.text.read(cx).value() != i.text
        {
            let text = i.text.clone();
            self.plan.text.update(cx, |b, cx| {
                let end = text.len();
                b.set_value(text, window, cx);
                b.set_selected_range(end..end, cx);
            });
        }
        if turned && edits.is_some() {
            let to = self.plan.text.read(cx).focus_handle(cx);
            to.focus(window, cx);
        } else if turned {
            self.write_on(window, cx);
        }
        if self.plan.to_tree != p.to_tree {
            self.plan.to_tree = p.to_tree;
            self.on_tree(window, cx);
        }
        let entry = p.chosen().map(|c| Key::of(c.1));
        if self.plan.entry != entry {
            let was = std::mem::replace(&mut self.plan.entry, entry);
            self.plan.scroll.set_offset(gpui::point(px(0.), px(0.)));
            // What was begun for another that still waits is there again with that one.
            let words = self.plan.reply.read(cx).value().to_string();
            if let Some(was) = was.filter(|_| !words.trim().is_empty()) {
                self.plan.begun.push((was, words));
            }
            let waits = |k: &Key| p.all.inbox.iter().any(|w| Key::of(w) == *k);
            self.plan.begun.retain(|b| waits(&b.0));
            let here = |b: &(Key, String)| self.plan.entry.as_ref() == Some(&b.0);
            let at = self.plan.begun.iter().position(here);
            let words = at.map(|at| self.plan.begun.swap_remove(at).1);
            let words = words.unwrap_or_default();
            let hint = p.chosen().map_or("", |c| super::inbox::hint(d, c.1));
            self.plan.reply.update(cx, |b, cx| {
                let end = words.len();
                b.set_value(words, window, cx);
                b.set_selected_range(end..end, cx);
                b.set_placeholder(hint, window, cx);
            });
        }
        if self.plan.inbox != p.inbox {
            self.plan.inbox = p.inbox;
            self.plan.scroll.set_offset(gpui::point(px(0.), px(0.)));
            if d.palette.is_none() && d.settings.is_none() && d.archive.is_none() {
                if p.inbox {
                    self.plan.focus.focus(window, cx);
                } else {
                    self.message.read(cx).focus_handle(cx).focus(window, cx);
                }
            }
        }
    }

    // ------------------------------------------------------------ over the sessions

    /// The inbox and what agents work through, over the sessions, as long as there is something in
    /// them.
    pub(super) fn plan_lines(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        self.store.with_state(|d| {
            let (all, waits) = (&d.plan.all, d.plan.all.inbox.len());
            let used = d.plan.is_used();
            if waits == 0 && !used {
                return None;
            }
            let on = d.plan.inbox && d.settings.is_none();
            let line = |id: &'static str, on: bool| {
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
                    .when(on, |e| e.bg(l.picked).text_color(l.on_accent))
                    .when(!on, |e| e.hover(move |s| s.bg(l.hover)))
            };
            let quiet = |on: bool| {
                div()
                    .text_size(px(12.))
                    .text_color(if on { l.on_accent } else { l.faint })
            };
            // Once there are intents it stays, or the tree would go up and down under the mouse.
            let inbox = (waits > 0 || used).then(|| {
                line("inbox", on)
                    .cursor_pointer()
                    .on_click(self.sends(|| Action::Intents(Deed::Inbox), cx))
                    .reach_on(if on { l.on_accent } else { l.accent })
                    .child(icon("inbox", 15.).text_color(if on { l.on_accent } else { l.quiet }))
                    .child(div().flex_1().child("Inbox"))
                    .when(waits > 0, |e| e.child(quiet(on).child(waits.to_string())))
            });
            let run = all.run;
            let about = run_line(all);
            let color = if all.paused.is_empty() {
                l.faint
            } else {
                l.warn
            };
            let counts = d.plan.counts;
            let agents = used.then(|| {
                let sign = if run { "pause" } else { "play" };
                line("run", false)
                    .gap(px(6.))
                    .cursor_pointer()
                    .on_click(once(
                        self.sends(move || Action::Intents(Deed::Run(!run)), cx),
                    ))
                    .reach(&l)
                    .child(icon(sign, 15.).text_color(if run { l.accent } else { l.text }))
                    .child(if run { "Pause" } else { "Run" })
                    .child(
                        div()
                            .id("at-once")
                            .px(px(4.))
                            .flex_none()
                            .rounded(px(5.))
                            .text_size(px(12.))
                            .text_color(if counts { l.text } else { l.faint })
                            .when(counts, |e| e.bg(l.line))
                            .hover(move |s| s.bg(l.line).text_color(l.text))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.deed(Deed::Counts, window, cx);
                            }))
                            .reach(&l)
                            .child(format!("{} at once", all.at_once.max(1))),
                    )
                    .child(div().flex_1())
                    .child(
                        quiet(false)
                            .min_w_0()
                            .truncate()
                            .text_color(color)
                            .child(about),
                    )
            });
            Some(
                div()
                    .px_2()
                    .pb_2()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .children(inbox)
                    .children(agents)
                    .children((used && counts).then(|| self.at_once(all.at_once.max(1), cx)))
                    .into_any_element(),
            )
        })
    }

    /// How many are worked on at the same time, to change that.
    fn at_once(&self, n: u64, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let step = |id: &'static str, name: &'static str, to: Option<u64>| {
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
                            move || Action::Intents(Deed::Ask(IntentAsk::AtOnce(to))),
                            cx,
                        ))
                        .reach(&l)
                })
                .child(name)
        };
        div()
            .mt_1()
            .mx_1()
            .p(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(8.))
            .bg(l.raised)
            .border_1()
            .border_color(l.line)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(l.quiet)
                    .child(AT_ONCE),
            )
            .child(
                div()
                    .h(px(28.))
                    .px(px(2.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(l.line)
                    .text_size(px(13.))
                    .child(step("fewer", "\u{2212}", (n > 1).then(|| n - 1)))
                    .child(div().w(px(20.)).text_center().child(n.to_string()))
                    .child(step("more-at-once", "+", Some(n + 1))),
            )
    }

    // ------------------------------------------------------------ on its own page

    /// The inbox, if it lies over the conversation.
    pub(super) fn sheet(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.store.with_state(|d| d.plan.inbox).then_some(())?;
        let it = self.inbox(window, cx);
        let page = div()
            .id("sheet")
            .key_context("Inbox")
            .track_focus(&self.plan.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let plain = !e.keystroke.modifiers.modified();
                if plain
                    && this.plan.focus.is_focused(window)
                    && this.inbox_key(&e.keystroke.key, e.is_held, window, cx)
                {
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

    /// The sessions above one, each of which a click goes to.
    pub(super) fn crumbs(&self, d: &Desk, id: &str, cx: &Context<Self>) -> Vec<AnyElement> {
        let l = self.look;
        let mut above = d.plan.all.above(id);
        above.reverse();
        let mut out = Vec::new();
        for (n, i) in above.into_iter().enumerate() {
            if n > 0 {
                out.push(
                    icon("chevron-right", 9.)
                        .text_color(l.faint)
                        .into_any_element(),
                );
            }
            out.push(
                self.session_name(("crumb", n), title_of(i), &i.id, cx)
                    .min_w(px(24.))
                    .max_w(px(200.))
                    .truncate()
                    .into_any_element(),
            );
        }
        out
    }

    /// The title of a session, quietly, which goes there.
    pub(super) fn session_name(
        &self,
        id: impl Into<ElementId>,
        title: &str,
        session: &str,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        let session = session.to_owned();
        div()
            .id(id)
            .text_color(l.faint)
            .cursor_pointer()
            .hover(gpui::Styled::underline)
            .on_click(self.sends(
                move || Action::Go {
                    session: session.clone(),
                    cwd: String::new(),
                },
                cx,
            ))
            .reach(&l)
            .child(SharedString::from(title.to_owned()))
    }
}
