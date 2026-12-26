//! The intent of the session in view, at the right of its chat, and what is done with it.

use crate::look::px;
use cheaphand_protocol::{Intent, IntentChange, NewIntent, Stage, StepState, WhyKind, parts_of};
use cheaphand_view::intents::{IntentAsk, Mark, title_of, why_line};
use gpui::base::Textarea;
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, ElementId, ExternalPaths, FontWeight, SharedString, div,
};

use super::intents::{color_of_mark, mark};
use super::reach::Reach as _;
use super::{Shell, icon};
use crate::desk::{Action, Desk};
use crate::intents::{Deed, is_asked};

/// How wide what an intent says is beside its chat.
pub(super) const WIDE: f32 = 336.;

fn new_under(id: &str) -> Deed {
    Deed::Ask(IntentAsk::Add(NewIntent {
        parent: id.to_owned(),
        ..NewIntent::default()
    }))
}

impl Shell {
    /// What the intent of the session in view says, if it has one, and what else is kept about it.
    pub(super) fn aim(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let inner = self.store.with_state(|d| {
            let i = d.intent_in_view()?;
            let more = self.parts(d, cx);
            Some(self.words_of_intent(d, i, cx).children(more))
        })?;
        Some(
            div()
                .id("intent-panel")
                .key_context("Aim")
                .w(px(WIDE))
                .max_w_full()
                .h_full()
                .flex_none()
                .bg(l.ground)
                .border_l_1()
                .border_color(l.line)
                .overflow_y_scroll()
                .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                    for p in paths.paths() {
                        this.attach(&p.display().to_string(), window, cx);
                    }
                }))
                .child(inner)
                .into_any_element(),
        )
    }

    /// The name of a part of it.
    fn part_name(&self, name: impl Into<SharedString>) -> gpui::Div {
        let l = self.look;
        div()
            .text_size(px(12.))
            .line_height(px(18.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(l.faint)
            .child(name.into())
    }

    fn words_of_intent(&self, d: &Desk, i: &Intent, cx: &Context<Self>) -> gpui::Div {
        let l = self.look;
        let part = || div().flex().flex_col().gap(px(3.));
        let edits = d.plan.edits == i.id;
        let says = |name: &'static str, text: &str| {
            part()
                .child(self.part_name(name))
                .child(div().w_full().child(text.trim().replace('`', "")))
        };
        let mut parts = Vec::new();
        if edits {
            parts.push(
                part()
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(l.accent)
                            .child(Textarea::new(&self.plan.text)),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(l.faint)
                            .child(
                                "Lines that begin with What:, Why:, Done when:, Found: or Open: are its parts.",
                            ),
                    ),
            );
        } else {
            let all = parts_of(&i.text);
            parts.extend(all.iter().map(|(name, text)| says(name, text)));
            if i.text.is_empty() {
                if !i.open.is_empty() {
                    parts.push(says("Open", &i.open));
                }
                let about = "It doesn't say yet when it is done. Find out in the chat what is wanted. /intent has the agent write it down.";
                parts.push(div().text_color(l.quiet).child(about));
            }
        }
        let steps = (!i.steps.is_empty()).then(|| {
            part()
                .child(self.part_name("Steps, by the agent"))
                .children(self.steps(i))
        });
        let word = if edits { "Done" } else { "Edit" };
        let foot = match i.stage {
            Stage::Open if d.plan.all.holds_others(&i.id) => "It is done by doing those under it.",
            Stage::Open if i.draft => {
                "Its agent begins once this is ready, in a folder of its own, and goes on in this chat."
            }
            Stage::Open => "Its agent begins here when its turn comes, in a folder of its own.",
            _ => "",
        };
        div()
            .px(px(18.))
            .py(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(px(13.))
            .line_height(px(20.))
            .children(self.why_card(d, i, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Intent"),
                    )
                    .child(self.deed_link("edit-intent", word, Deed::Edit(!edits), cx)),
            )
            .children(parts)
            .children(steps)
            .child(div().h(px(1.)).flex_none().bg(l.line))
            .child(self.under_it(d, i, cx))
            .when(!foot.is_empty(), |e| {
                e.child(div().text_size(px(12.5)).text_color(l.faint).child(foot))
            })
    }

    /// What it waits for its user with, where the chat doesn't ask it.
    fn why_card(&self, d: &Desk, i: &Intent, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let w = i.why.as_ref()?;
        let text = match w.kind {
            WhyKind::Question | WhyKind::Permission => return None,
            WhyKind::SaysDone if !w.text.is_empty() => w.text.clone(),
            WhyKind::Failed | WhyKind::Stopped if !w.text.is_empty() => w.text.clone(),
            _ => why_line(w),
        };
        let says = w.kind == WhyKind::SaysDone && !w.text.is_empty();
        let review = d.reviews_of(&i.id).find(|(_, r)| !r.done);
        let review = review.filter(|_| is_asked(i)).map(|(a, _)| {
            let id = a.id;
            self.push("intent-review", "Review it", false)
                .on_click(self.sends(move || Action::Review(id), cx))
        });
        Some(
            div()
                .p(px(12.))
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
                            .text_size(px(12.))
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

    fn steps(&self, i: &Intent) -> Vec<gpui::Div> {
        let l = self.look;
        let one = |s: &cheaphand_protocol::Step| {
            let sign = div()
                .size(px(16.))
                .mt(px(2.))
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
            div().py(px(1.)).flex().gap(px(8.)).child(sign).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(s.state == StepState::Done, |e| e.text_color(l.faint))
                    .child(s.text.clone()),
            )
        };
        i.steps.iter().map(one).collect()
    }

    /// The intents right under it, and what makes one more.
    fn under_it(&self, d: &Desk, i: &Intent, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let all = d.plan.all.under(&i.id);
        let all: Vec<_> = all.filter(|c| !c.plain && !c.archived).collect();
        let one = |(n, c): (usize, &&Intent)| {
            let m = Mark::of(c);
            let to = c.id.clone();
            div()
                .id(("under-intent", n))
                .h(px(28.))
                .mx(px(-6.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(l.raised))
                .on_click(self.sends(
                    move || Action::Go {
                        session: to.clone(),
                        cwd: String::new(),
                    },
                    cx,
                ))
                .reach(&l)
                .child(mark(m, None, &l))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .when(m == Mark::Done, |e| e.text_color(l.faint))
                        .child(title_of(c).to_owned()),
                )
        };
        let new = new_under(&i.id);
        div()
            .flex()
            .flex_col()
            .when(!all.is_empty(), |e| e.child(self.part_name("Under it")))
            .children(all.iter().enumerate().map(one))
            .child(
                self.icon_link("new-under", "plus", "New one under it", new, cx)
                    .into_any_element(),
            )
    }

    // ------------------------------------------------------------ over the window

    /// How the intent in view stands, and what is done with it most often from there.
    pub(super) fn aim_buttons(
        &self,
        d: &Desk,
        i: &Intent,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let l = self.look;
        let id = &i.id;
        let mut out = Vec::new();
        let m = Mark::of(i);
        let ask = |change| {
            let session = id.clone();
            Deed::Ask(IntentAsk::Change { session, change })
        };
        if !narrow {
            let state = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .mr_2()
                .text_size(px(13.))
                .text_color(color_of_mark(m, &l))
                .child(mark(m, None, &l))
                .child(m.word());
            out.push(state.into_any_element());
        }
        let mut button = |id: &'static str, word: &'static str, main: bool, it: Deed| {
            out.push(self.deed_button(id, word, main, it, cx).into_any_element());
        };
        let failed = i
            .why
            .as_ref()
            .is_some_and(|w| matches!(w.kind, WhyKind::Stopped | WhyKind::Failed));
        match m {
            Mark::Draft if i.text.trim().is_empty() => {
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
                        this.deed(Deed::Edit(true), window, cx);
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
                let ready = ask(IntentChange::Ready { under: false });
                button("ready", "Ready", true, ready);
            }
            Mark::Ready if d.plan.all.may_start(id) => {
                button("start", "Start now", false, Deed::Start(id.clone()));
            }
            Mark::Working => {
                let session = id.clone();
                let stop = Deed::Ask(IntentAsk::Stop { session });
                button("stop-intent", "Stop", false, stop);
            }
            Mark::NeedsYou if is_asked(i) => {
                button("not-yet", "Not yet", false, Deed::Missing);
                button("agree", "Yes, it's done", true, ask(IntentChange::Agree));
            }
            Mark::NeedsYou if failed => {
                button("again", "Start again", true, Deed::Start(id.clone()));
            }
            Mark::Done => button("reopen", "Open again", false, ask(IntentChange::Reopen)),
            _ => {}
        }
        let id = id.clone();
        out.push(
            div()
                .id("intent-more")
                .size(px(28.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .on_click(self.sends(move || Action::Row(id.clone()), cx))
                .reach(&l)
                .child(icon("more", 16.).text_color(l.quiet))
                .into_any_element(),
        );
        out
    }

    /// Has the agent write the intent from what was said in its chat, once there is something.
    pub(super) fn make_intent(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let name = self.store.with_state(|d| {
            let i = d.intent_in_view()?;
            let c = &d.in_view().chat;
            let there = i.draft && !i.is_over() && c.has_talk() && !c.busy;
            there.then_some(if i.text.is_empty() {
                "Write the intent"
            } else {
                "Bring the intent up to date"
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
                        .on_click(self.sends(|| Action::Intents(Deed::Make), cx)),
                )
                .into_any_element(),
        )
    }

    /// What the chat of an intent says before anything was said in it.
    pub(super) fn aim_hello(&self, i: &Intent, cx: &Context<Self>) -> gpui::Div {
        let l = self.look;
        let (what, about) = if i.needs_intent() {
            (
                "What do you want?",
                "Find out here what there is to know. Nothing starts before you say so.",
            )
        } else if i.draft {
            (
                "Is it all there?",
                "Talk it through here, or mark it as ready. Its agent then works in this chat.",
            )
        } else {
            ("Its agent works here", "What you say steers it.")
        };
        let open = (i.needs_intent() && !i.open.is_empty()).then(|| {
            div()
                .mt_3()
                .max_w(px(520.))
                .text_center()
                .child(i.open.clone())
        });
        let inner = div()
            .w_full()
            .px_6()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(what),
            )
            .child(div().text_center().text_color(l.faint).child(about))
            .children(open);
        self.over_talk(inner, cx)
    }

    // ------------------------------------------------------------ in a conversation

    /// What an agent laid out under its session, as it stands now. The last such call can be taken
    /// back.
    pub(super) fn laid_out_card(
        &self,
        key: u64,
        pieces: &[cheaphand_view::Piece],
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        self.store.with_state(|d| {
            let c = &d.in_view().chat;
            let all = &d.plan.all;
            let mut family = all.family(&c.session);
            let last = c.entries.iter().rev().find_map(|e| match &e.body {
                cheaphand_view::Body::Call(c) => c.laid().map(|_| e.key),
                _ => None,
            });
            let undo = last == Some(key) && all.can_undo(&c.session);
            let mut rows = Vec::new();
            for (n, p) in pieces.iter().enumerate() {
                let i = if p.id == "this" {
                    all.of(&c.session)
                } else {
                    let at = { family.iter() }.skip(1).position(|id| {
                        let known = !p.id.is_empty() && id.starts_with(&p.id);
                        let i = all.of(id).filter(|i| !i.archived);
                        let title = if p.id.is_empty() { &p.title } else { &p.id };
                        i.is_some_and(|i| known || i.title == *title)
                    });
                    at.and_then(|at| all.of(&family.remove(at + 1)))
                };
                let gone = i.is_none();
                let says = i
                    .map_or_else(|| p.says.clone(), Intent::in_a_line)
                    .replace('`', "");
                let to = i.map(|i| i.id.clone());
                let m = i.map_or(Mark::Draft, Mark::of);
                rows.push(
                    div()
                        .id(ElementId::from(("laid", key * 1000 + n as u64)))
                        .h(px(28.))
                        .pl(px(10. + 18. * p.deep as f32))
                        .pr(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(6.))
                        .when(gone, |e| e.text_color(l.faint))
                        .when_some(to, |e, to| {
                            e.cursor_pointer()
                                .hover(move |s| s.bg(l.raised))
                                .on_click(self.sends(
                                    move || Action::Go {
                                        session: to.clone(),
                                        cwd: String::new(),
                                    },
                                    cx,
                                ))
                        })
                        .child(if gone {
                            mark(Mark::Chat, None, &l)
                        } else {
                            mark(m, None, &l)
                        })
                        .child(
                            div()
                                .w(px(180. - 18. * p.deep as f32))
                                .flex_none()
                                .truncate()
                                .child(match i {
                                    Some(i) if p.id != "this" => title_of(i).to_owned(),
                                    _ => p.title.clone(),
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(l.quiet)
                                .child(if gone { "Taken back".to_owned() } else { says }),
                        ),
                );
            }
            let session = c.session.clone();
            let foot = undo.then(|| {
                let ask = Deed::Ask(IntentAsk::Undo { session });
                div()
                    .mt(px(4.))
                    .pl(px(14.))
                    .pr(px(8.))
                    .py(px(7.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(l.line)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(l.faint)
                            .child(
                                "Nothing starts in a draft. Change, move or archive any of them.",
                            ),
                    )
                    .child(self.deed_button("take-back", "Take back the drafts", false, ask, cx))
            });
            div()
                .mt_1()
                .mb_2()
                .pt(px(4.))
                .when(foot.is_none(), |e| e.pb(px(4.)))
                .rounded(px(10.))
                .border_1()
                .border_color(l.line)
                .text_size(px(13.))
                .child(div().px(px(4.)).children(rows))
                .children(foot)
                .into_any_element()
        })
    }
}
