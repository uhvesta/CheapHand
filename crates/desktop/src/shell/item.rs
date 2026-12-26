//! An item of the todo tree: what it says at the left, and its chat beside it.

use cheaphand_protocol::{
    Attachment, AttachmentKind, Item, ItemChange, NewItem, StepState, WhyKind,
};
use cheaphand_view::todo::{Mark, TodoAsk, title_of};
use gpui::base::{Input, Textarea};
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, ElementId, ExternalPaths, Focusable, FontWeight, SharedString,
    Window, div, px,
};

use super::panel::{label, label_color, plus_minus};
use super::reach::Reach as _;
use super::todo::{chip, color_of_mark, mark};
use super::{Click, Shell, icon};
use crate::desk::{Action, Desk};
use crate::todo::{Deed, Want, Wants, is_asked};

/// The widest that what an item says gets.
const WORDS: f32 = 520.;

impl Shell {
    /// The conversation with what its item says beside it, or by itself where it has none.
    pub(super) fn with_item(
        &mut self,
        talk: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = self.store.clone();
        let (item, over) = store.with_state(|d| (d.item_in_view(), d.plan.over_chat));
        if item == 0 {
            return talk(self, window, cx);
        }
        let narrow = self.alone(window);
        if narrow && !over {
            return talk(self, window, cx);
        }
        let words = store.with_state(|d| self.words_of_item(d, cx));
        let l = self.look;
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(!narrow, |e| {
                        e.max_w(px(WORDS)).border_r_1().border_color(l.line)
                    })
                    .child(words),
            )
            .when(!narrow, |e| e.child(talk(self, window, cx)))
            .into_any_element()
    }

    /// The name of a part of it, with what stands beside that.
    fn part_name(&self, name: impl Into<SharedString>) -> gpui::Div {
        let l = self.look;
        div()
            .text_size(px(12.5))
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(l.faint)
            .child(name.into())
    }

    fn words_of_item(&self, d: &Desk, cx: &Context<Self>) -> AnyElement {
        let id = d.item_in_view();
        let Some(i) = d.plan.item(id) else {
            return div().into_any_element();
        };
        let wants = d.plan.wants.as_ref();
        let part = || div().flex().flex_col().gap(px(4.));
        div()
            .id("item-words")
            .key_context("Todo")
            .size_full()
            .track_scroll(&self.plan.scroll)
            .overflow_y_scroll()
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                for p in paths.paths() {
                    let target = p.display().to_string();
                    let change = ItemChange::Attach { target };
                    this.deed(Deed::Ask(TodoAsk::Change { id, change }), window, cx);
                }
            }))
            .child(
                div()
                    .px(px(24.))
                    .py(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .children(self.why_card(i, cx))
                    .child(
                        div()
                            .text_size(px(18.))
                            .line_height(px(26.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(Input::new(&self.plan.title)),
                    )
                    .child(
                        part()
                            .child(self.part_name("Done when"))
                            .child(Textarea::new(&self.plan.outcome)),
                    )
                    .children(wants.map(|w| self.proposal(d, w, cx)))
                    .children((!i.steps.is_empty()).then(|| {
                        part()
                            .child(self.part_name("Steps, by the agent"))
                            .children(self.steps(i))
                    }))
                    .children(self.inside(d, i, cx).map(|all| {
                        part()
                            .child(self.part_name("In it"))
                            .child(div().mx(px(-6.)).children(all))
                    }))
                    .child(self.links(d, i, cx))
                    .children(self.also_knows(d, i)),
            )
            .into_any_element()
    }

    /// What it waits for its user with, where the chat doesn't ask it.
    fn why_card(&self, i: &Item, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let w = i.why.as_ref()?;
        let text = match w.kind {
            WhyKind::Question | WhyKind::Permission => return None,
            WhyKind::AllDone => "All in it is done. Is it?".to_owned(),
            _ if w.text.is_empty() => cheaphand_view::todo::why_line(w),
            _ => w.text.clone(),
        };
        let says = w.kind == WhyKind::SaysDone && !w.text.is_empty();
        let review = i.links.iter().rev().find(|a| a.review.is_some());
        let review = review.filter(|_| is_asked(i)).map(|a| {
            self.push("item-review", "Review it", false)
                .on_click(self.review_click(i.id, a.clone(), cx))
        });
        Some(
            div()
                .p(px(14.))
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .rounded(px(10.))
                .border_1()
                .border_color(l.warn.opacity(0.5))
                .when(says, |e| {
                    e.child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(l.warn)
                            .child("It says it's done"),
                    )
                })
                .child(div().w_full().child(text))
                .children(review)
                .into_any_element(),
        )
    }

    fn steps(&self, i: &Item) -> Vec<gpui::Div> {
        let l = self.look;
        let one = |s: &cheaphand_protocol::Step| {
            let sign = div()
                .size(px(16.))
                .mt(px(3.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center();
            let sign = match s.state {
                StepState::Done => sign.child(icon("check", 13.).text_color(l.good)),
                StepState::Doing => sign.child(super::side::dot(Some(l.accent), 8.)),
                StepState::Open => sign.child(
                    div()
                        .size(px(7.))
                        .rounded_full()
                        .border_1()
                        .border_color(l.faint),
                ),
            };
            div().py(px(2.)).flex().gap(px(8.)).child(sign).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(s.state == StepState::Done, |e| e.text_color(l.faint))
                    .child(s.text.clone()),
            )
        };
        i.steps.iter().map(one).collect()
    }

    /// The items right under it.
    fn inside(&self, d: &Desk, i: &Item, cx: &Context<Self>) -> Option<Vec<AnyElement>> {
        let l = self.look;
        let all: Vec<_> = d.plan.tree.todo.under(i.id).collect();
        if all.is_empty() {
            return None;
        }
        let one = |c: &Item| {
            let id = c.id;
            let m = Mark::of(c);
            div()
                .id(ElementId::from(("inside", id)))
                .h(px(30.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(l.raised))
                .on_click(self.sends(move || Action::Todo(Deed::Open(id)), cx))
                .reach(&l)
                .child(mark(m, None, &l))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(m == Mark::Dropped, gpui::Styled::line_through)
                        .when(matches!(m, Mark::Done | Mark::Dropped), |e| {
                            e.text_color(l.faint)
                        })
                        .child(title_of(c).to_owned()),
                )
                .when(m == Mark::Draft, |e| {
                    e.child(chip("Draft", l.quiet, l.line))
                })
                .into_any_element()
        };
        Some(all.into_iter().map(one).collect())
    }

    fn links(&self, d: &Desk, i: &Item, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let id = i.id;
        let rows = i.links.iter().enumerate();
        let rows: Vec<_> = rows.map(|(n, a)| self.link_line(i, n, a, cx)).collect();
        let from = d.plan.item(i.from).map(|f| {
            div()
                .flex()
                .gap_2()
                .child(div().flex_none().text_color(l.faint).child("Came from"))
                .child(
                    self.deed_link("came-from", title_of(f).to_owned(), Deed::Open(f.id), cx)
                        .min_w_0()
                        .truncate(),
                )
        });
        let new = NewItem {
            parent: id,
            ..NewItem::default()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(!rows.is_empty() || from.is_some(), |e| {
                e.child(self.part_name("Links"))
            })
            .children(from)
            .when(!rows.is_empty(), |e| {
                e.child(
                    div()
                        .p(px(4.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(l.line)
                        .children(rows),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_4()
                    .child(self.icon_link(
                        "attach-item",
                        "plus",
                        "Attach a link or a file",
                        Deed::Attach(id),
                        cx,
                    ))
                    .child(self.icon_link(
                        "add-under",
                        "plus",
                        "Add an item in it",
                        Deed::Ask(TodoAsk::Add(new)),
                        cx,
                    )),
            )
    }

    fn link_line(&self, i: &Item, n: usize, a: &Attachment, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let review = a.review.as_deref();
        let (id, link) = (i.id, a.id);
        let gone = Deed::Ask(TodoAsk::Change {
            id,
            change: ItemChange::Detach { id: link },
        });
        div()
            .id(("item-link", n))
            .group("line")
            .min_h(px(30.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(move |s| s.bg(l.raised))
            .on_click(self.review_click(id, a.clone(), cx))
            .reach(&l)
            .child(label(a.label(), label_color(a, &l)))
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
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(l.faint)
                    // That of a review has its own form behind it.
                    .when(review.is_none(), |e| e.child(a.about.clone())),
            )
            .children(review.map(|r| plus_minus(r.add, r.del, &l)))
            // A review stays as long as its session has it.
            .when(review.is_none(), |e| {
                e.child(
                    div()
                        .id(("item-unlink", n))
                        .size(px(18.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .rounded(px(5.))
                        .invisible()
                        .group_hover("line", |s| s.visible())
                        .hover(move |s| s.bg(l.line))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.deed(gone.clone(), window, cx);
                        }))
                        .child(icon("x", 11.).text_color(l.faint)),
                )
            })
            .into_any_element()
    }

    /// Opens what is attached to an item: a review here, and the rest where it belongs.
    fn review_click(&self, item: u64, a: Attachment, cx: &Context<Self>) -> Click {
        Box::new(
            cx.listener(move |this, _: &ClickEvent, window, cx| match a.kind {
                AttachmentKind::Review => {
                    let review = Box::new(a.clone());
                    this.deed(Deed::OpenReview { item, review }, window, cx);
                }
                AttachmentKind::File => cx.open_with_system(std::path::Path::new(&a.target)),
                AttachmentKind::Pull | AttachmentKind::Web => cx.open_url(&a.target),
            }),
        )
    }

    /// What its agent is told besides its own words.
    fn also_knows(&self, d: &Desk, i: &Item) -> Option<gpui::Div> {
        let l = self.look;
        let above = d.plan.tree.todo.above(i.id);
        let all: Vec<_> = { above.into_iter() }
            .filter(|a| !a.outcome.is_empty())
            .map(title_of)
            .collect();
        let (last, first) = all.split_last()?;
        let names = if first.is_empty() {
            (*last).to_owned()
        } else {
            format!("{} and {last}", first.join(", "))
        };
        Some(
            div()
                .text_size(px(12.5))
                .text_color(l.faint)
                .child(format!("Its agent also knows the words of {names}.")),
        )
    }

    // ------------------------------------------------------------ what a planning chat proposed

    fn proposal(&self, d: &Desk, w: &Wants, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let i = d.plan.item(w.of);
        let n = w.count();
        let own = [&w.base.title, &w.base.outcome].map(|t| !t.is_empty());
        let about = match w.all.len() {
            0 => String::new(),
            1 => "One item. Leave it out or change its words first.".to_owned(),
            n => format!("{n} items. Leave some out or change their words first."),
        };
        let lines = w.all.iter().enumerate();
        let lines: Vec<_> = lines.map(|(at, one)| self.wanted(w, at, one, cx)).collect();
        let draft = i.is_some_and(|i| i.draft);
        let buttons = div()
            .p(px(12.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(l.line);
        let buttons =
            if n == 0 {
                let on = own.contains(&true);
                buttons.children(on.then(|| {
                    self.deed_button("take", "Use it", true, Deed::Take { ready: false }, cx)
                }))
            } else {
                let ready = Deed::Take { ready: true };
                let word = format!("Add {n} as ready");
                buttons
                    .child(self.deed_button("take", word, true, ready, cx))
                    .child(self.deed_button(
                        "take-drafts",
                        "Add as drafts",
                        false,
                        Deed::Take { ready: false },
                        cx,
                    ))
            };
        let line = |name: &'static str, text: &str| {
            (!text.is_empty()).then(|| {
                div()
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(l.faint)
                            .child(name),
                    )
                    .child(text.to_owned())
            })
        };
        let named = i.map_or("", title_of);
        div()
            .rounded(px(12.))
            .border_1()
            .border_color(l.accent)
            .overflow_hidden()
            .child(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(l.line)
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Proposed for {named}")),
                    )
                    .when(!about.is_empty(), |e| {
                        e.child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(18.))
                                .text_color(l.faint)
                                .child(about),
                        )
                    }),
            )
            .when(own.contains(&true), |e| {
                e.child(
                    div()
                        .px(px(14.))
                        .pt(px(10.))
                        .pb(px(if lines.is_empty() { 10. } else { 2. }))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(line("Title", &w.base.title))
                        .children(line("Done when", &w.base.outcome)),
                )
            })
            .when(!lines.is_empty(), |e| {
                e.child(div().px(px(14.)).py(px(8.)).children(lines))
            })
            .child(
                buttons
                    .child(div().flex_1())
                    .child(
                        self.deed_link("refuse", "Not now", Deed::Refuse, cx)
                            .text_color(l.faint),
                    )
                    .when(draft && n > 0, |e| {
                        e.child(
                            div()
                                .w_full()
                                .text_size(px(12.5))
                                .line_height(px(18.))
                                .text_color(l.faint)
                                .child(format!("They start once {named} is ready too.")),
                        )
                    }),
            )
    }

    /// One of the items that are proposed.
    fn wanted(&self, w: &Wants, at: usize, one: &Want, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let on = one.on;
        let edits = w.edits == Some(at);
        let tick = div()
            .id(("tick", at))
            .mt(px(3.))
            .size(px(16.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .border_1()
            .border_color(if on { l.accent } else { l.faint })
            .cursor_pointer()
            .when(on, |e| {
                e.bg(l.accent)
                    .child(icon("check", 11.).text_color(l.on_accent))
            })
            .on_click(self.sends(move || Action::Todo(Deed::Tick(at)), cx))
            .reach_on(if on { l.on_accent } else { l.accent });
        let words = if edits {
            div()
                .key_context("Todo")
                .flex_1()
                .min_w_0()
                .px(px(8.))
                .py(px(4.))
                .flex()
                .flex_col()
                .rounded(px(7.))
                .bg(l.field)
                .child(div().h(px(24.)).child(Input::new(&self.plan.want_title)))
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .child(Textarea::new(&self.plan.want_outcome)),
                )
        } else {
            let done = if one.outcome.is_empty() {
                "It doesn't say when it is done".to_owned()
            } else {
                format!("Done when: {}", cheaphand_text::one_line(&one.outcome))
            };
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .when(!on, |e| e.text_color(l.faint))
                        .child(one.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .text_color(l.faint)
                        .child(done),
                )
        };
        let sign = if edits { "check" } else { "pen" };
        div()
            .py(px(5.))
            .pl(px(20. * one.deep as f32))
            .flex()
            .gap(px(10.))
            .child(tick)
            .child(words)
            .child(
                div()
                    .id(("edit", at))
                    .size(px(22.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(l.hover))
                    .on_click(self.sends(move || Action::Todo(Deed::Edit(Some(at))), cx))
                    .reach(&l)
                    .child(icon(sign, 13.).text_color(l.quiet)),
            )
            .into_any_element()
    }

    // ------------------------------------------------------------ over the window

    /// How the item in view stands, and what is done with it most often from there.
    pub(super) fn item_buttons(
        &self,
        d: &Desk,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let l = self.look;
        let id = d.item_in_view();
        let Some(i) = d.plan.item(id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let m = Mark::of(i);
        let ask = |change| Deed::Ask(TodoAsk::Change { id, change });
        if narrow {
            let word = if d.plan.over_chat { "Chat" } else { "Details" };
            out.push(
                self.deed_button("turn", word, false, Deed::Turn, cx)
                    .into_any_element(),
            );
        } else {
            let state = div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .mr_1()
                .text_size(px(13.))
                .text_color(color_of_mark(m, &l))
                .child(mark(m, None, &l))
                .child(m.word());
            out.push(state.into_any_element());
        }
        let mut button = |id: &'static str, word: &'static str, main: bool, it: Deed| {
            out.push(self.deed_button(id, word, main, it, cx).into_any_element());
        };
        match m {
            Mark::Draft if i.outcome.trim().is_empty() => {
                let off = div()
                    .id("ready-off")
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(7.))
                    .bg(l.line)
                    .text_size(px(13.))
                    .text_color(l.faint)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        let to = this.plan.outcome.read(cx).focus_handle(cx);
                        to.focus(window, cx);
                    }))
                    .child("Ready");
                if !narrow {
                    let why = div()
                        .flex_none()
                        .text_size(px(12.5))
                        .text_color(l.faint)
                        .child("First say when it's done");
                    out.push(why.into_any_element());
                }
                out.push(off.into_any_element());
            }
            Mark::Draft => {
                button(
                    "ready",
                    "Ready",
                    true,
                    ask(ItemChange::Ready { under: false }),
                );
            }
            Mark::Ready if d.plan.tree.todo.may_start(id) => {
                button("start", "Start now", false, Deed::Start(id));
            }
            Mark::Working => button("stop-item", "Stop", false, Deed::Ask(TodoAsk::Stop { id })),
            Mark::NeedsYou if is_asked(i) => {
                button("not-yet", "Not yet", false, Deed::Missing);
                button("agree", "Yes, it's done", true, ask(ItemChange::Agree));
            }
            Mark::NeedsYou
                if i.why
                    .as_ref()
                    .is_some_and(|w| matches!(w.kind, WhyKind::Stopped | WhyKind::Failed)) =>
            {
                button("again", "Start again", true, Deed::Start(id));
            }
            Mark::Done | Mark::Dropped => {
                button("reopen", "Open again", false, ask(ItemChange::Reopen));
            }
            Mark::Ready | Mark::NeedsYou => {}
        }
        let more = self.button("item-more", "more", false, cx, || Action::Todo(Deed::More));
        out.push(more.into_any_element());
        out
    }

    /// The two chats of an item, once there are two.
    pub(super) fn item_chats(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        self.store.with_state(|d| {
            let t = d.in_view();
            let i = d.plan.item(t.item)?;
            if i.session.is_empty() {
                return None;
            }
            let tab = |id: &'static str, word: &'static str, planned: bool| {
                let on = t.planned == planned;
                div()
                    .id(id)
                    .h_full()
                    .flex()
                    .items_center()
                    .border_b_2()
                    .border_color(if on {
                        l.accent
                    } else {
                        gpui::transparent_black()
                    })
                    .text_color(if on { l.text } else { l.faint })
                    .cursor_pointer()
                    .hover(move |s| s.text_color(l.text))
                    .on_click(self.sends(move || Action::Todo(Deed::Chat { planned }), cx))
                    .reach(&l)
                    .child(word)
            };
            Some(
                div()
                    .h(px(34.))
                    .px(px(24.))
                    .flex()
                    .flex_none()
                    .gap(px(18.))
                    .border_b_1()
                    .border_color(l.line)
                    .text_size(px(12.5))
                    .child(tab("work-chat", "Its work", false))
                    .child(tab("plan-chat", "Planning", true))
                    .into_any_element(),
            )
        })
    }

    /// Fills in the item from what was said in the chat that plans it, once there is something.
    pub(super) fn make_item(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let name = self.store.with_state(|d| {
            let t = d.in_view();
            let there = t.item != 0 && t.planned && t.chat.has_talk() && !t.chat.busy;
            there.then_some(match d.plan.wants {
                Some(_) => "Bring it up to date",
                None => "Fill in the item",
            })
        })?;
        Some(
            div()
                .mx(px(24.))
                .mb_2()
                .flex()
                .flex_none()
                .child(
                    self.make_button(name)
                        .on_click(self.sends(|| Action::Todo(Deed::Make), cx)),
                )
                .into_any_element(),
        )
    }

    /// What the chat of an item says before anything was said in it.
    pub(super) fn item_hello(&self, planned: bool) -> gpui::Div {
        let l = self.look;
        let (what, about) = if planned {
            (
                "What do you want?",
                "Find out here what there is to know. Nothing starts before you say so.",
            )
        } else {
            ("Its agent starts here", "What you say steers it.")
        };
        div()
            .absolute()
            .inset_0()
            .px_6()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .child(
                div()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(what),
            )
            .child(div().text_center().text_color(l.faint).child(about))
    }
}
