//! The page of a review, in place of the conversation. All of it is review-base's but the bar over
//! it, which leads back, and says what the page can't know.

use cheaphand_text::one_line;
use cheaphand_view::Subject;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Window, div, px};

use super::reach::Reach as _;
use super::side::dealt;
use super::{Shell, icon, open_page};
use crate::aside::{PageOf, Reading};
use crate::desk::Action;
use crate::look::Look;

/// What the bar and the page need to know.
struct Said {
    /// It was opened from the inbox.
    inbox: bool,
    title: String,
    about: String,
    url: String,
    /// Why there is no page yet.
    lacks: Option<String>,
    unsent_why: String,
    /// The agent waits for an answer.
    asks: Option<String>,
    again: Option<Action>,
    /// To be through with a review, or not after all.
    dealt: Option<(&'static str, Action)>,
    /// A checkout without changes, whose files can be looked at.
    clean: Option<String>,
}

impl Shell {
    pub(super) fn review(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        let narrow = self.alone(window);
        self.mind_files(narrow, cx);
        let none = self.parts.is_none();
        let said = self.store.with_state(|d| {
            let p = d.page.as_ref()?;
            let t = d.in_view();
            let again = match &p.of {
                PageOf::Pull(id) => {
                    let about = d.about(&t.chat.session);
                    let a = about.attachments.iter().find(|a| a.id == *id);
                    a.map(|a| Action::Pull {
                        attachment: a.clone(),
                        again: true,
                    })
                }
                _ => None,
            };
            Some(Said {
                inbox: d.plan.reviews.is_some(),
                title: p.title.clone(),
                about: p.about.clone(),
                url: p.url.clone(),
                lacks: match &p.state {
                    Reading::There(_) if none => Some("Nothing is changed.".to_owned()),
                    Reading::There(_) => None,
                    Reading::Waits => Some("Reading the changes…".to_owned()),
                    Reading::Failed(why) => Some(why.clone()),
                },
                unsent_why: t.unsent_why.clone(),
                asks: t.chat.questions.first().map(|q| match &q.subject {
                    Subject::Permission { tool, detail, .. } if detail.is_empty() => one_line(tool),
                    Subject::Permission { detail, .. } => one_line(detail),
                    Subject::Question { text, .. } => one_line(text),
                }),
                clean: match (&p.of, &p.state) {
                    (PageOf::Checkout(root), Reading::There(_)) if none => Some(root.clone()),
                    _ => None,
                },
                again,
                dealt: match p.of {
                    // The bar over it asks for more where it is about an item.
                    PageOf::Review(id) if d.judged().is_none() => {
                        let session = &t.chat.session;
                        d.review_of(session, id).map(|(_, r)| {
                            let word = if r.done {
                                "Not done yet"
                            } else {
                                "Done with it"
                            };
                            (word, dealt(session, id, !r.done))
                        })
                    }
                    _ => None,
                },
            })
        })?;
        let bar = self.review_bar(&said, narrow, cx);
        let body = match said.lacks {
            Some(why) => div()
                .flex_1()
                .p_6()
                .flex()
                .flex_col()
                .items_start()
                .gap_3()
                .text_color(l.faint)
                .child(why)
                .children(said.clean.clone().map(|root| {
                    bar_word("browse", "Look at the files", &l)
                        .text_color(l.accent)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.browses = Some(root.clone());
                            let store = this.store.clone();
                            store.with_state(|d| this.mind_parts(d, window, cx));
                            cx.notify();
                        }))
                }))
                .into_any_element(),
            None => self.pieces(),
        };
        Some(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(bar)
                .child(body)
                .into_any_element(),
        )
    }

    fn review_bar(&self, said: &Said, narrow: bool, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let word = |id: &'static str, text: &'static str| bar_word(id, text, &l);
        let url = said.url.clone();
        let again = said.again.clone();
        // Its own title says all that there is to say while the page shows it.
        let about = match &said.lacks {
            Some(_) => said.title.clone(),
            None => said.about.clone(),
        };
        div()
            .h(px(36.))
            .px_4()
            .flex()
            .flex_none()
            .items_center()
            .gap_4()
            .border_b_1()
            .border_color(l.line)
            .text_size(px(12.5))
            .child(
                bar_word("back", "", &l)
                    .flex()
                    .items_center()
                    .gap_1()
                    .on_click(self.sends(|| Action::ClosePage, cx))
                    .child(icon("chevron-left", 12.).text_color(l.faint))
                    .child(if said.inbox { "Inbox" } else { "Conversation" }),
            )
            .children(said.asks.clone().map(|asks| {
                // Its question stands in the conversation, out of sight.
                div()
                    .id("asks")
                    .min_w_0()
                    .h(px(24.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(l.warn)
                    .cursor_pointer()
                    .hover(move |s| s.bg(l.hover))
                    .on_click(self.sends(|| Action::ClosePage, cx))
                    .reach(&l)
                    .child(div().flex_none().text_color(l.warn).child("Waits for you:"))
                    .child(div().min_w_0().truncate().child(asks))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if said.unsent_why.is_empty() {
                        l.faint
                    } else {
                        l.bad
                    })
                    .child(if said.unsent_why.is_empty() {
                        about
                    } else {
                        said.unsent_why.clone()
                    }),
            )
            .children(self.unfinished())
            .children(again.map(|a| {
                word("read-again", "Read again").on_click(self.sends(move || a.clone(), cx))
            }))
            .children(
                said.dealt.clone().map(|(text, a)| {
                    word("dealt", text).on_click(self.sends(move || a.clone(), cx))
                }),
            )
            .when(!url.is_empty() && !narrow, |e| {
                e.child(
                    word("open-page", "Open on GitHub")
                        .on_click(move |_, _, cx| open_page(&url, cx)),
                )
            })
            .into_any_element()
    }
}

/// A quiet word that does something.
fn bar_word(id: &'static str, text: &'static str, l: &Look) -> gpui::Stateful<gpui::Div> {
    let l = *l;
    div()
        .id(id)
        .flex_none()
        .text_color(l.faint)
        .cursor_pointer()
        .hover(move |s| s.text_color(l.text))
        .reach(&l)
        .child(text)
}
