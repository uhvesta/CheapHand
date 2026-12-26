//! What its owner keeps about the session in view. The model is given none of it but the instructions
//! that the session has of its own.

use std::path::Path;

use cheaphand_protocol::{AboutChange, Attachment, AttachmentKind, OwnPrompt, Stands, Thread};
use cheaphand_text::plural;
use gpui::base::Textarea;
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, ExternalPaths, Focusable as _, FontWeight, Hsla, SharedString,
    Window, div,
};

use super::reach::Reach as _;
use super::side::{color_of, dot};
use super::{Click, Shell, icon, open_page, show_file};
use crate::aside::{Purpose, files_changed, last_change, pulls_said};
use crate::desk::{Action, Desk};
use crate::look::{Look, px};
use crate::tree::{Group, ago};

pub(super) const WIDE: f32 = 272.;
/// Files and events that show in the panel.
const FEW: usize = 8;

/// The ground of an attachment's label.
pub(super) fn label_color(a: &Attachment, l: &Look) -> Hsla {
    match a.label().as_str() {
        "PR" => gpui::rgb(0x001f_8b3d).into(),
        "REVIEW" => gpui::rgb(0x0082_50df).into(),
        "DIFF" | "LINK" => gpui::rgb(0x000a_63ce).into(),
        "PNG" | "JPG" | "JPEG" | "GIF" | "WEBP" | "SVG" => gpui::rgb(0x008a_5bd0).into(),
        _ if l.dark => gpui::rgb(0x006a_6a72).into(),
        _ => gpui::rgb(0x006e_6e73).into(),
    }
}

/// A small word on a ground of its own.
pub(super) fn label(word: String, ground: Hsla) -> gpui::Div {
    div()
        .min_w(px(32.))
        .px(px(5.))
        .flex_none()
        .flex()
        .justify_center()
        .rounded(px(3.))
        .bg(ground)
        .text_size(px(9.5))
        .line_height(px(15.))
        .font_weight(FontWeight::BOLD)
        .text_color(gpui::white())
        .child(word)
}

/// The word at the right of a part's name, and what a click on it does.
type More = (&'static str, Click);

impl Shell {
    pub(super) fn panel(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        if let Some(intent) = self.aim(cx) {
            return intent;
        }
        let store = self.store.clone();
        let parts = store.with_state(|d| self.parts(d, cx));
        div()
            .id("panel-body")
            .w(px(WIDE))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(14.))
            .px_4()
            .py_3()
            .bg(l.panel)
            .border_l_1()
            .border_color(l.line)
            .overflow_y_scroll()
            .text_size(px(13.))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                for p in paths.paths() {
                    this.attach(&p.display().to_string(), window, cx);
                }
            }))
            .children(parts)
            .into_any_element()
    }

    pub(super) fn attach(&mut self, target: &str, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.store.with_state(|d| d.in_view().chat.session.clone());
        let change = AboutChange::Attach {
            target: target.to_owned(),
        };
        self.send(Action::Change { session, change }, window, cx);
    }

    fn asks_for(&self, purpose: Purpose, cx: &Context<Self>) -> Click {
        self.sends(move || Action::Palette(Some(purpose)), cx)
    }

    /// A part of the panel, with its name, what may be done to it, and what is in it.
    fn part(
        &self,
        d: &Desk,
        key: &'static str,
        name: impl Into<SharedString>,
        more: Vec<More>,
        inner: Vec<AnyElement>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let open = d.shows(key);
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id(key)
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(l.faint)
                            .cursor_pointer()
                            .on_click(self.sends(move || Action::Fold(key.to_owned()), cx))
                            .reach(&l)
                            .child(self.arrow(open))
                            .child(name.into()),
                    )
                    .children(more.into_iter().map(|(word, click)| {
                        div()
                            .id(word)
                            .pl_2()
                            .text_size(px(12.))
                            .text_color(l.accent)
                            .cursor_pointer()
                            .hover(gpui::Styled::underline)
                            .on_click(click)
                            .reach(&l)
                            .child(word)
                    })),
            )
            .when(open, |e| e.children(inner))
            .into_any_element()
    }

    /// The instructions that the session has of its own, where there are any or some are written.
    fn own_prompt(
        &self,
        d: &Desk,
        session: &str,
        p: &OwnPrompt,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        let writes = self.plan.instructs == session && !session.is_empty();
        if p.text.is_empty() && !writes {
            return None;
        }
        let edit: Click = if writes {
            Box::new(cx.listener(|this, _: &ClickEvent, window, cx| this.keep_prompt(window, cx)))
        } else {
            let (id, text) = (session.to_owned(), p.text.clone());
            Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.edit_prompt(&id, &text, window, cx);
            }))
        };
        let none = Action::Change {
            session: session.to_owned(),
            change: AboutChange::Prompt {
                text: String::new(),
                alone: false,
            },
        };
        let take: Click = Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.plan.instructs.clear();
            this.send(none.clone(), window, cx);
        }));
        let says = if writes {
            div()
                .my(px(4.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(l.accent)
                .child(Textarea::new(&self.plan.prompt))
        } else {
            div().w_full().child(p.text.replace('`', ""))
        };
        let whose = match p.theirs {
            true => "Yours, for this session alone.",
            false => "From the agent above, for this session alone.",
        };
        let place = match p.alone {
            true => " They stand in place of cheaphand's own prompt.",
            false => "",
        };
        let foot = div()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(l.faint)
            .child(format!(
                "{whose}{place} A change counts from the next message."
            ));
        let more = vec![
            (if writes { "Done" } else { "Edit" }, edit),
            ("Remove", take),
        ];
        let inner = vec![says.into_any_element(), foot.into_any_element()];
        Some(self.part(d, "panel:prompt", "Instructions", more, inner, cx))
    }

    fn edit_prompt(&mut self, id: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        id.clone_into(&mut self.plan.instructs);
        let text = text.to_owned();
        self.plan.prompt.update(cx, |b, cx| {
            let end = text.len();
            b.set_value(text, window, cx);
            b.set_selected_range(end..end, cx);
        });
        let to = self.plan.prompt.read(cx).focus_handle(cx);
        to.focus(window, cx);
        cx.notify();
    }

    /// Those that were written hold from now on.
    pub(super) fn keep_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let session = std::mem::take(&mut self.plan.instructs);
        if session.is_empty() {
            return;
        }
        let text = self.plan.prompt.read(cx).value().to_string();
        let alone = self.store.with_state(|d| d.about(&session).prompt.alone);
        let change = AboutChange::Prompt { text, alone };
        self.send(Action::Change { session, change }, window, cx);
        self.write_on(window, cx);
        cx.notify();
    }

    /// A small button that takes something away.
    fn away(&self, id: (&'static str, usize), action: Action, cx: &Context<Self>) -> AnyElement
    where
        Action: Clone,
    {
        let l = self.look;
        div()
            .id(id)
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
                this.send(action.clone(), window, cx);
            }))
            .child(icon("x", 11.).text_color(l.faint))
            .into_any_element()
    }

    /// The name of a session, which goes there.
    fn session_link(
        &self,
        d: &Desk,
        id: (&'static str, usize),
        session: &str,
        before: &str,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        let title = d.title_of(session);
        let cwd = d.entry_of(session).map(|s| s.cwd.clone());
        let (cwd, session) = (cwd.unwrap_or_default(), session.to_owned());
        let color = color_of(d.group_of(&session), &l);
        div()
            .id(id)
            .group("line")
            .h(px(24.))
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .on_click(self.sends(
                move || Action::Go {
                    session: session.clone(),
                    cwd: cwd.clone(),
                },
                cx,
            ))
            .reach(&l)
            .child(dot(Some(color), 7.))
            .when(!before.is_empty(), |e| {
                e.child(
                    div()
                        .flex_none()
                        .text_color(l.faint)
                        .child(before.to_owned()),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(l.accent)
                    .child(title),
            )
    }

    #[expect(clippy::too_many_lines, reason = "one part after another")]
    pub(super) fn parts(&self, d: &Desk, cx: &Context<Self>) -> Vec<AnyElement> {
        let l = self.look;
        let c = &d.in_view().chat;
        let session = c.session.as_str();
        let about = d.about(session);
        let change = |change: AboutChange| Action::Change {
            session: session.to_owned(),
            change,
        };
        let named = |name: &str, n: usize| match n {
            0 => name.to_owned(),
            n => format!("{name} · {n}"),
        };
        let mut out = Vec::new();

        let standing = Group::now(d.entry_of(session), None);
        if !standing.calls() && standing != Group::Open {
            let status = div()
                .id("standing")
                .h(px(24.))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_click(self.asks_for(Purpose::Stand, cx))
                .reach(&l)
                .child(dot(Some(color_of(standing, &l)), 8.))
                .child(standing.name());
            let status = vec![status.into_any_element()];
            out.push(self.part(d, "panel:status", "Status", vec![], status, cx));
        }

        out.extend(self.own_prompt(d, session, &about.prompt, cx));

        let attachments = about.attachments.iter().enumerate();
        let mut inner: Vec<_> = attachments
            .map(|(i, a)| self.attachment(d, i, a, change(AboutChange::Detach { id: a.id }), cx))
            .collect();
        for (i, a) in pulls_said(c, about).into_iter().enumerate() {
            let add = change(AboutChange::Attach {
                target: a.target.clone(),
            });
            inner.push(
                div()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.5))
                    .text_color(l.faint)
                    .child(div().flex_1().min_w_0().truncate().child(a.name))
                    .child(
                        div()
                            .id(("attach-said", i))
                            .text_color(l.accent)
                            .cursor_pointer()
                            .on_click(self.sends(move || add.clone(), cx))
                            .reach(&l)
                            .child("Attach"),
                    )
                    .into_any_element(),
            );
        }
        if !inner.is_empty() {
            let name = named("Attachments", about.attachments.len());
            out.push(self.part(d, "panel:attachments", name, vec![], inner, cx));
        }

        let files = files_changed(d.in_view());
        let whole = d.in_view().changed.files.is_some();
        // What was all taken back still has a checkout to look at.
        if !files.is_empty() || c.entries.iter().any(cheaphand_view::Entry::changed) {
            let mut inner: Vec<AnyElement> = Vec::new();
            for (i, f) in files.iter().take(FEW).enumerate() {
                let key = last_change(c, &f.path).map_or(0, |e| e.key);
                inner.push(
                    div()
                        .id(("changed-file", i))
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .on_click(self.sends(
                            move || {
                                if whole {
                                    Action::SessionChanges
                                } else {
                                    Action::Changes(key)
                                }
                            },
                            cx,
                        ))
                        .reach(&l)
                        .child(div().flex_1().min_w_0().truncate().child(f.path.clone()))
                        .child(plus_minus(f.add, f.del, &l))
                        .into_any_element(),
                );
            }
            if files.len() > FEW {
                inner.push(
                    div()
                        .text_color(l.faint)
                        .child(format!("and {}", plural(files.len() - FEW, "more file")))
                        .into_any_element(),
                );
            }
            inner.push(
                div()
                    .id("all-changes")
                    .text_color(l.faint)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(l.text))
                    .on_click(self.sends(|| Action::AllChanges, cx))
                    .reach(&l)
                    .child("All changes of the checkout")
                    .into_any_element(),
            );
            let name = named("Files changed", files.len());
            out.push(self.part(d, "panel:files", name, vec![], inner, cx));
        }

        // Those over one with an intent stand over the window.
        let above = d.parent_of(session);
        if let Some(p) = above.filter(|_| d.intent_in_view().is_none()) {
            let parent = self.session_link(d, ("parent", 0), p, "", cx);
            let parent = vec![parent.into_any_element()];
            out.push(self.part(d, "panel:parent", "Parent", vec![], parent, cx));
        }

        let links = about.links.iter().enumerate().map(|(i, to)| {
            let gone = change(AboutChange::Unlink {
                session: to.session.clone(),
            });
            self.session_link(d, ("link", i), &to.session, &to.label, cx)
                .child(self.away(("unlink", i), gone, cx))
                .into_any_element()
        });
        let inner: Vec<_> = links.collect();
        if !inner.is_empty() {
            let name = named("Links", about.links.len());
            out.push(self.part(d, "panel:links", name, vec![], inner, cx));
        }

        let back = d.links_to(session);
        if !back.is_empty() {
            let inner = back.iter().enumerate().map(|(i, (id, _, word))| {
                self.session_link(d, ("back", i), id, word, cx)
                    .into_any_element()
            });
            let name = named("Linked from", back.len());
            out.push(self.part(d, "panel:back", name, vec![], inner.collect(), cx));
        }

        let tags = about.tags.iter().enumerate().map(|(i, t)| {
            let gone = change(AboutChange::Tag {
                tag: t.clone(),
                on: false,
            });
            div()
                .group("line")
                .h(px(22.))
                .pl_2()
                .pr(px(3.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .bg(l.field)
                .text_size(px(12.5))
                .child(format!("#{t}"))
                .child(self.away(("untag", i), gone, cx))
                .into_any_element()
        });
        if !about.tags.is_empty() {
            let tags = div().flex().flex_wrap().gap(px(6.)).children(tags);
            let tags = vec![tags.into_any_element()];
            out.push(self.part(d, "panel:tags", "Tags", vec![], tags, cx));
        }

        if !about.past.is_empty() {
            let used = d.entry_of(session).map_or(0, |s| s.used + s.ago);
            let inner = about.past.iter().rev().take(FEW).map(|p| {
                let when = if used > p.at {
                    ago(used - p.at)
                } else {
                    "now".to_owned()
                };
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.5))
                    .child(div().flex_1().min_w_0().truncate().child(p.text.clone()))
                    .child(div().flex_none().text_color(l.faint).child(when))
                    .into_any_element()
            });
            out.push(self.part(d, "panel:past", "History", vec![], inner.collect(), cx));
        }
        // The one way to more of it.
        let add = div()
            .id("add")
            .h(px(28.))
            .flex()
            .items_center()
            .gap_2()
            .text_color(l.faint)
            .cursor_pointer()
            .hover(move |s| s.text_color(l.text))
            .on_click(self.asks_for(Purpose::Add, cx))
            .reach(&l)
            .child(icon("plus", 13.).text_color(l.faint))
            .child("Add");
        out.push(add.into_any_element());
        out
    }

    fn attachment(
        &self,
        d: &Desk,
        i: usize,
        a: &Attachment,
        gone: Action,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        // What a review is about shows in numbers, with the comments that are still open.
        let review = a.review.as_deref();
        let left = review.map_or(0, |_| {
            let c = &d.in_view().chat;
            let of = |t: &&Thread| {
                let own = t.root.is_empty() && Path::new(&c.cwd).starts_with(&a.target);
                t.stands != Stands::Resolved && (t.root == a.target || own)
            };
            c.notes.iter().filter(of).count()
        });
        let it = a.clone();
        let on = d.in_view().chat.host.clone();
        let open = cx.listener(move |this, _: &ClickEvent, window, cx| match it.kind {
            AttachmentKind::Pull => {
                let attachment = it.clone();
                this.send(
                    Action::Pull {
                        attachment,
                        again: false,
                    },
                    window,
                    cx,
                );
            }
            AttachmentKind::Review => this.send(Action::Review(it.id), window, cx),
            AttachmentKind::Web => open_page(&it.target, cx),
            // What it names here is another file.
            AttachmentKind::File if !on.is_empty() => {
                let text = format!("It is on {on}, where no program here can open it.");
                this.send(Action::Say(text), window, cx);
            }
            AttachmentKind::File => show_file(&it.target, cx),
        });
        div()
            .id(("attachment", i))
            .group("line")
            .w_full()
            .py(px(4.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(7.))
            .cursor_pointer()
            .hover(move |s| s.bg(l.hover))
            .on_click(open)
            .reach(&l)
            .child(label(a.label(), label_color(a, &l)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .line_height(px(18.))
                            .when(review.is_some_and(|r| r.new), |e| {
                                e.font_weight(FontWeight::SEMIBOLD)
                            })
                            .child(a.name.clone()),
                    )
                    .children(review.map(|r| {
                        plus_minus(r.add, r.del, &l)
                            .text_size(px(11.5))
                            .line_height(px(15.))
                            .when(left > 0, |e| {
                                let open = format!("{left} open");
                                e.child(div().truncate().text_color(l.faint).child(open))
                            })
                    }))
                    .when(review.is_none() && !a.about.is_empty(), |e| {
                        e.child(
                            div()
                                .truncate()
                                .text_size(px(11.5))
                                .line_height(px(15.))
                                .text_color(l.faint)
                                .child(a.about.clone()),
                        )
                    }),
            )
            // It is new, or was sent again, and nobody has looked.
            .when(review.is_some_and(|r| r.new), |e| {
                e.child(div().id(("review-new", i)).child(dot(Some(l.accent), 7.)))
            })
            .child(self.away(("detach", i), gone, cx))
            .into_any_element()
    }
}

/// `+4 −1`, in their colors.
pub(super) fn plus_minus(add: u64, del: u64, l: &Look) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .gap(px(5.))
        .text_size(px(12.))
        .when(add > 0 || del == 0, |e| {
            e.child(div().text_color(l.good).child(format!("+{add}")))
        })
        .when(del > 0, |e| {
            e.child(div().text_color(l.bad).child(format!("−{del}")))
        })
}
