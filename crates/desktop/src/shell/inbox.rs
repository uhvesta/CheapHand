//! The inbox: what waits for its user, from any session, and what is said to
//! that right there.

use cheaphand_protocol::{IntentChange, Waiting, WhyKind};
use cheaphand_text::plural;
use cheaphand_view::intents::{IntentAsk, Mark, path_of, why_line};
use cheaphand_view::plain_command;
use gpui::base::text::{TextView, TextViewState};
use gpui::base::{SelectableText, Textarea};
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, Focusable, FontWeight, Window, actions, canvas, div};

use super::breaks::kept;
use super::intents::mark;
use super::panel::plus_minus;
use super::reach::Reach as _;
use super::{Shell, icon};
use crate::desk::{Action, Desk};
use crate::intents::{Deed, Key};
use crate::look::{MONO, px};
use crate::tree::ago;

actions!(inbox, [SayIt, LineThere]);

/// How wide the list is beside what an entry says.
const LIST: f32 = 400.;

/// What the box for the answer says while it is empty, or nothing where there is none.
pub(super) fn hint(d: &Desk, w: &Waiting) -> &'static str {
    match w.why.kind {
        WhyKind::Question => "Your answer",
        WhyKind::SaysDone | WhyKind::AllDone if d.plan.of(&w.session).is_some() => {
            "What is missing?"
        }
        _ => "",
    }
}

/// Milliseconds since `at`, which is Unix time.
fn since(at: u64) -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    (now.unwrap_or_default().as_millis() as u64).saturating_sub(at)
}

/// The kind of an entry in a word or two.
const fn kind_of(w: &Waiting) -> &'static str {
    match w.why.kind {
        WhyKind::Question => "Question",
        WhyKind::Permission => "Asks for permission",
        WhyKind::SaysDone => "Says it's done",
        WhyKind::AllDone => "All under it is done",
        WhyKind::Stopped => "Stopped before it was done",
        WhyKind::Failed => "Something went wrong",
        WhyKind::Review => "Review",
    }
}

fn title(w: &Waiting) -> String {
    let title = if w.title.is_empty() {
        why_line(&w.why)
    } else {
        cheaphand_text::one_line(&w.title)
    };
    if w.why.kind == WhyKind::Permission {
        return plain_command(&title).into_owned();
    }
    title
}

impl Shell {
    pub(super) fn inbox(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let narrow = self.alone(window);
        let store = self.store.clone();
        let text = store.with_state(|d| d.plan.chosen().map(|c| words_of(c.1)));
        let said = text.map(|t| self.laid_out(&t, cx));
        store.with_state(|d| {
            let Some((at, w)) = d.plan.chosen() else {
                return div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(l.faint)
                    .child("Nothing waits for you.")
                    .into_any_element();
            };
            let one = narrow && d.plan.picked;
            let all = d.plan.all.inbox.iter().enumerate();
            let rows: Vec<_> = all
                .map(|(i, w)| self.entry_line(d, i, w, i == at && !narrow, cx))
                .collect();
            let list = div()
                .id("inbox-list")
                .h_full()
                .overflow_y_scroll()
                .map(|e| {
                    if narrow {
                        e.flex_1().min_w_0()
                    } else {
                        e.w(px(LIST)).flex_shrink(1.).min_w(px(260.)).border_r_1()
                    }
                })
                .border_color(l.line)
                .children(rows);
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .when(!one, |e| e.child(list))
                .when(one || !narrow, |e| {
                    e.children(said.map(|s| self.entry_open(d, w, &s, one, cx)))
                })
                .into_any_element()
        })
    }

    /// The words of an entry, laid out once.
    fn laid_out(&mut self, text: &str, cx: &mut Context<Self>) -> Entity<TextViewState> {
        if let Some((_, state)) = self.plan.said.as_ref().filter(|s| s.0 == text) {
            return state.clone();
        }
        let state = cx.new(|cx| TextViewState::markdown(&kept(text), cx).selectable(true));
        self.plan.said = Some((text.to_owned(), state.clone()));
        state
    }

    fn entry_sign(&self, w: &Waiting) -> AnyElement {
        let l = self.look;
        let m = match w.why.kind {
            WhyKind::Review => return icon("diff", 16.).text_color(l.accent).into_any_element(),
            WhyKind::Failed => {
                return icon("warning", 16.).text_color(l.bad).into_any_element();
            }
            WhyKind::SaysDone | WhyKind::AllDone => Mark::Done,
            WhyKind::Question | WhyKind::Permission | WhyKind::Stopped => Mark::NeedsYou,
        };
        mark(m, None, &l).into_any_element()
    }

    fn entry_line(
        &self,
        d: &Desk,
        at: usize,
        w: &Waiting,
        on: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let key = Key::of(w);
        let kind = div().flex().gap_2().child(kind_of(w));
        let kind = match w.review.as_ref().and_then(|a| a.review.as_deref()) {
            Some(r) => kind
                .child(plus_minus(r.add, r.del, &l))
                .child(format!("in {}", plural(r.files as usize, "file"))),
            None => kind,
        };
        let mut path = path_of(&d.plan.all, w);
        path.retain(|p| !p.is_empty());
        div()
            .id(("entry", at))
            .px(px(16.))
            .py(px(10.))
            .flex()
            .gap(px(12.))
            .border_b_1()
            .border_color(l.line)
            .cursor_pointer()
            .when(on, |e| e.bg(l.raised))
            .when(!on, |e| e.hover(move |s| s.bg(l.panel)))
            .on_click(self.sends(move || Action::Intents(Deed::Entry(Some(key.clone()))), cx))
            .child(div().pt(px(3.)).child(self.entry_sign(w)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title(w)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(l.faint)
                                    .child(ago(since(w.why.at))),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .line_height(px(20.))
                            .text_color(l.quiet)
                            .child(kind),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(l.faint)
                            .child(path.join(" › ")),
                    ),
            )
            .into_any_element()
    }

    /// An entry with all that it says, and what can be said to it.
    fn entry_open(
        &self,
        d: &Desk,
        w: &Waiting,
        said: &Entity<TextViewState>,
        back: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let review = w.review.as_ref().and_then(|a| a.review.as_deref());
        let is_code = w.why.kind == WhyKind::Permission;
        let place = (!w.chat.is_empty()).then(|| w.chat.clone());
        let place = place.map(|p| {
            self.deed_link("entry-from", p, Deed::Chatting(Box::new(w.clone())), cx)
                .min_w_0()
                .truncate()
        });
        let head = div()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(13.))
            .text_color(l.faint)
            .child(div().flex_none().child(match review {
                Some(_) => "Review from",
                None => kind_of(w),
            }))
            .when(review.is_none() && place.is_some(), |e| e.child("in"))
            .children(place);
        let body = if is_code {
            div()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .bg(l.panel)
                .border_1()
                .border_color(l.line)
                .font_family(MONO)
                .text_size(px(12.5))
                .line_height(px(19.))
                .child(SelectableText::new(
                    "entry-code",
                    // As in a conversation: what the user allows has to be what runs.
                    plain_command(&w.why.text).into_owned(),
                ))
        } else {
            div().child(TextView::new(said))
        };
        let foot = review.map(|r| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(13.))
                .text_color(l.faint)
                .child(plural(r.files as usize, "file"))
                .child(plus_minus(r.add, r.del, &l))
        });
        // Nobody allows what they can't see without being told that there is more.
        let more = is_code && self.plan.more;
        let more = more.then(|| {
            div()
                .text_size(px(13.))
                .text_color(l.warn)
                .child("Scroll to see all of it")
        });
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("entry-open")
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&self.plan.scroll)
                    .overflow_y_scroll()
                    .px(px(24.))
                    .py(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .when(back, |e| {
                        e.child(self.icon_link(
                            "entries",
                            "chevron-left",
                            "Inbox",
                            Deed::Entry(None),
                            cx,
                        ))
                    })
                    .child(
                        div()
                            .text_size(px(18.))
                            .line_height(px(25.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title(w)),
                    )
                    .child(head)
                    .child(body.mt_2().max_w(px(720.)))
                    .children(self.entry_choices(w, cx)),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(24.))
                    .pt(px(8.))
                    .pb(px(18.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children((!hint(d, w).is_empty()).then(|| self.reply_box()))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .children(self.entry_buttons(d, w, cx))
                            .child(div().flex_1())
                            .children(more)
                            .children(foot),
                    ),
            )
            .child(self.mind_more(cx))
            .into_any_element()
    }

    /// Looks whether there is more of the entry, once it is laid out.
    fn mind_more(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (me, scroll) = (cx.weak_entity(), self.plan.scroll.clone());
        let mind = move |_, _: &mut Window, cx: &mut App| {
            let more = scroll.max_offset().y + scroll.offset().y > px(1.);
            let _ = me.update(cx, |this, cx| {
                if std::mem::replace(&mut this.plan.more, more) != more {
                    cx.notify();
                }
            });
        };
        canvas(mind, |_, (), _, _| {}).absolute().size_0()
    }

    fn reply_box(&self) -> impl IntoElement + use<> {
        let l = self.look;
        div()
            .key_context("Reply")
            .px(px(12.))
            .py(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(l.line)
            .bg(if l.dark { l.raised } else { l.ground })
            .child(Textarea::new(&self.plan.reply))
    }

    /// What a question offers to choose from.
    fn entry_choices(&self, w: &Waiting, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        if w.why.kind != WhyKind::Question || w.why.choices.is_empty() {
            return None;
        }
        let all = w.why.choices.iter().enumerate().map(|(i, c)| {
            let text = c.label.clone();
            div()
                .id(("choose", i))
                .px_2()
                .py(px(4.))
                .flex()
                .gap_2()
                .rounded(px(7.))
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                    if e.click_count() < 2 {
                        this.answer_entry(&text, window, cx);
                    }
                }))
                .reach(&l)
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
                        .border_color(l.line)
                        .text_size(px(11.))
                        .text_color(l.faint)
                        .child((i + 1).to_string()),
                )
                .child(div().child(c.label.clone()))
                .when(!c.about.is_empty(), |e| {
                    e.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(l.faint)
                            .child(c.about.clone()),
                    )
                })
        });
        Some(div().mx(px(-8.)).children(all).into_any_element())
    }

    /// What can be said to an entry at once, the most likely first.
    fn entry_buttons(&self, d: &Desk, w: &Waiting, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let mut add = |id: &'static str, word: &'static str, main: bool, it: Deed| {
            out.push(self.deed_button(id, word, main, it, cx).into_any_element());
        };
        let aims = d.plan.of(&w.session).is_some();
        let ask = |change| {
            let session = w.session.clone();
            Deed::Ask(IntentAsk::Change { session, change })
        };
        let allow = |yes| {
            Deed::Ask(IntentAsk::Allow {
                session: w.session.clone(),
                question: w.why.id.clone(),
                yes,
            })
        };
        let seen = || {
            Deed::Ask(IntentAsk::Seen {
                session: w.session.clone(),
            })
        };
        match w.why.kind {
            WhyKind::Review => {
                add(
                    "entry-main",
                    "Review it",
                    true,
                    Deed::Review(Box::new(w.clone())),
                );
            }
            WhyKind::Permission => {
                add("entry-main", "Allow", true, allow(true));
                add("entry-no", "Don't allow", false, allow(false));
            }
            WhyKind::Question => {}
            WhyKind::SaysDone | WhyKind::AllDone if aims => {
                add(
                    "entry-main",
                    "Yes, it's done",
                    true,
                    ask(IntentChange::Agree),
                );
            }
            WhyKind::Stopped | WhyKind::Failed if aims => {
                add(
                    "entry-main",
                    "Start again",
                    true,
                    Deed::Start(w.session.clone()),
                );
            }
            _ => add("entry-main", "OK", true, seen()),
        }
        let word = match w.why.kind {
            WhyKind::Question => Some(("Answer", true)),
            WhyKind::SaysDone | WhyKind::AllDone if aims => Some(("Not yet", false)),
            _ => None,
        };
        out.extend(word.map(|(word, main)| {
            self.push("entry-say", word, main)
                .on_click(cx.listener(|this, e: &gpui::ClickEvent, window, cx| {
                    if e.click_count() < 2 {
                        this.say_it(window, cx);
                    }
                }))
                .into_any_element()
        }));
        let chat = Deed::Chatting(Box::new(w.clone()));
        out.push(
            self.deed_button("entry-chat", "Open its chat", false, chat, cx)
                .into_any_element(),
        );
        out
    }

    /// Gives what stands in the box to the entry that is in view, or puts the keys there while
    /// nothing does.
    pub(super) fn say_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.plan.reply.read(cx).value().trim().to_owned();
        if text.is_empty() {
            let to = self.plan.reply.read(cx).focus_handle(cx);
            return to.focus(window, cx);
        }
        self.answer_entry(&text, window, cx);
    }

    fn answer_entry(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ask = self.store.with_state(|d| {
            let (_, w) = d.plan.chosen()?;
            let text = text.to_owned();
            Some(match w.why.kind {
                WhyKind::Question => IntentAsk::Reply {
                    session: w.session.clone(),
                    question: w.why.id.clone(),
                    text,
                },
                _ => IntentAsk::Change {
                    session: w.session.clone(),
                    change: IntentChange::NotYet { text },
                },
            })
        });
        if let Some(ask) = ask {
            self.deed(Deed::Say(Box::new(Deed::Ask(ask))), window, cx);
            self.write_on(window, cx);
        }
    }

    /// A key on the page of the inbox while no box of it has them.
    pub(super) fn inbox_key(
        &mut self,
        key: &str,
        held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let chosen = self.store.with_state(|d| {
            let w = d.plan.chosen()?.1;
            Some((w.clone(), !hint(d, w).is_empty()))
        });
        let Some((w, says)) = chosen else {
            return false;
        };
        match key {
            "up" | "down" => self.deed(Deed::Step { back: key == "up" }, window, cx),
            // Whatever it does was done when it was pressed.
            _ if held => {}
            "enter" if w.why.kind == WhyKind::Review => {
                self.enter_repeats();
                self.deed(Deed::Review(Box::new(w)), window, cx);
            }
            "enter" if says => {
                self.deed(Deed::Entry(Some(Key::of(&w))), window, cx);
                let to = self.plan.reply.read(cx).focus_handle(cx);
                to.focus(window, cx);
            }
            "enter" => {
                self.enter_repeats();
                self.deed(Deed::Chatting(Box::new(w)), window, cx);
            }
            _ => {
                let n = key.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
                let choice = n.and_then(|n| w.why.choices.get(n));
                let Some(c) = choice else { return false };
                self.answer_entry(&c.label.clone(), window, cx);
            }
        }
        true
    }
}

/// What an entry has to say, as Markdown.
fn words_of(w: &Waiting) -> String {
    let review = w.review.as_ref().and_then(|a| a.review.as_deref());
    match review {
        Some(r) if !r.body.is_empty() => r.body.clone(),
        Some(r) => format!("On `{}`, into `{}`.", r.branch, r.base),
        // Its title says it all.
        None if w.why.text.trim() == title(w) => String::new(),
        None => w.why.text.clone(),
    }
}
