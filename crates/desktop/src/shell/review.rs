//! The page with a diff, line by line.

// With review-base's pieces, most of this waits for a build without them.
#![cfg_attr(feature = "review-base", allow(dead_code, unused_imports))]

use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use gpui::base::{Scrollbar, Textarea};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Focusable, FontWeight, HighlightStyle, ListOffset, SharedString,
    StyledText, Window, div, list, px,
};

use super::panel::{label, plus_minus};
use super::{Shell, icon};
use crate::aside::{Page, PageOf, Reading};
use crate::changes::{Changes, Kind, Line};
use crate::desk::{Action, Desk};
use crate::look::{Look, MONO};
use crate::notes::{Notes, Place, Said, Stands, Thread};

const ROW: f32 = 20.;

/// The widest that a comment gets.
const NOTE: f32 = 640.;
/// Where the code begins, after its numbers and its sign.
const CODE: f32 = 104.;

/// A line of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Item {
    Line(usize),
    Thread(u64),
    Writing,
}

/// The lines that show while some files are folded, with the comments under those they are on.
fn items(c: &Changes, folded: &[usize], notes: &Notes, session: &str) -> Vec<Item> {
    let mut out = Vec::with_capacity(c.lines.len());
    let writing = notes.writing.as_ref();
    let any = writing.is_some() || notes.threads.iter().any(|t| t.session == session);
    for (i, l) in c.lines.iter().enumerate() {
        if l.kind != Kind::File && folded.contains(&l.file) {
            continue;
        }
        out.push(Item::Line(i));
        if !any {
            continue;
        }
        let Some(at) = Place::of(&c.files[l.file].name, l) else {
            continue;
        };
        out.extend(notes.on(session, &at).map(|t| Item::Thread(t.id)));
        if writing.is_some_and(|w| w.at == at && w.to.is_none()) {
            out.push(Item::Writing);
        }
    }
    out
}

impl Shell {
    /// Puts the lines of the page and the box for a comment in step with the store.
    pub(super) fn mind_review(&mut self, d: &Desk, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(feature = "review-base")]
        self.mind_parts(d, window, cx);
        let session = &d.in_view().chat.session;
        let there = d.page.as_ref().and_then(|p| match &p.state {
            Reading::There(c) => Some((p, c)),
            _ => None,
        });
        let mut h = DefaultHasher::new();
        if let Some((p, c)) = there {
            (p.of, &p.folded, c.lines.len(), session, d.notes.rev).hash(&mut h);
        }
        let now = h.finish();
        if self.diff_of != now {
            self.diff_of = now;
            let new = there.map_or_else(Vec::new, |(p, c)| items(c, &p.folded, &d.notes, session));
            let old = &self.diff_rows;
            let same = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
            let most = old.len().min(new.len()) - same;
            let tail = old.iter().rev().zip(new.iter().rev()).take(most);
            let tail = tail.take_while(|(a, b)| a == b).count();
            self.diff_list
                .splice(same..old.len() - tail, new.len() - tail - same);
            for (i, _) in new
                .iter()
                .enumerate()
                .filter(|(_, i)| !matches!(i, Item::Line(_)))
            {
                self.diff_list.remeasure_items(i..i + 1);
            }
            self.diff_rows = Rc::new(new);
        }
        let noted = d.notes.writing.as_ref().map(|w| (w.at.clone(), w.to));
        if self.noted != noted {
            if noted.is_some() {
                self.note.update(cx, |m, cx| m.set_value("", window, cx));
                self.note.read(cx).focus_handle(cx).focus(window, cx);
            }
            self.noted = noted;
        }
    }

    /// Shows a place of the diff, near the top.
    fn show_line(&mut self, at: &Place, cx: &mut Context<Self>) {
        let rows = self.diff_rows.clone();
        let found = self.store.with_state(|d| {
            let Some(Page {
                state: Reading::There(c),
                ..
            }) = &d.page
            else {
                return None;
            };
            rows.iter().position(|r| {
                let Item::Line(i) = r else { return false };
                let l = &c.lines[*i];
                Place::of(&c.files[l.file].name, l).as_ref() == Some(at)
            })
        });
        if let Some(item_ix) = found {
            self.diff_list.scroll_to(ListOffset {
                item_ix: item_ix.saturating_sub(3),
                offset_in_item: px(0.),
            });
            cx.notify();
        }
    }

    pub(super) fn review(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let page = store.with_state(|d| {
            let p = d.page.as_ref()?;
            let (counts, state) = match &p.state {
                Reading::There(c) => (Some((c.add(), c.del())), Ok(c.files.len())),
                Reading::Waits => (None, Err("Reading the diff…".to_owned())),
                Reading::Failed(why) => (None, Err(why.clone())),
            };
            Some((
                p.title.clone(),
                p.about.clone(),
                p.label,
                p.url.clone(),
                p.of,
                counts,
                state,
            ))
        });
        let (title, about, word, url, of, counts, state) = page?;
        let ground = match of {
            PageOf::Pull(_) => gpui::rgb(0x001f_8b3d).into(),
            PageOf::Turn(_) => gpui::rgb(0x000a_63ce).into(),
        };
        let unsent = self.store.with_state(|d| {
            let n = d.notes.unsent(&d.in_view().chat.session);
            (n > 0).then_some(n)
        });
        let button = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .h(px(26.))
                .px_3()
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(7.))
                .border_1()
                .border_color(l.line)
                .bg(l.ground)
                .text_size(px(12.5))
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .child(text)
        };
        let again = self.store.with_state(|d| {
            let PageOf::Pull(id) = d.page.as_ref()?.of else {
                return None;
            };
            let about = d.about(&d.in_view().chat.session);
            about.attachments.iter().find(|a| a.id == id).cloned()
        });
        let head = div()
            .h(px(52.))
            .px_4()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(l.line)
            .child(
                div()
                    .id("back")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .text_size(px(12.5))
                    .text_color(l.faint)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(l.text))
                    .on_click(self.sends(|| Action::ClosePage, cx))
                    .child(
                        icon("chevron-right", 12.)
                            .text_color(l.faint)
                            .with_transformation(gpui::Transformation::rotate(gpui::percentage(
                                0.5,
                            ))),
                    )
                    .child("Conversation"),
            )
            .when(matches!(of, PageOf::Pull(_)), |e| {
                e.child(label(word.to_owned(), ground))
            })
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when(!about.is_empty(), |e| {
                        e.child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .line_height(px(15.))
                                .text_color(l.faint)
                                .child(about),
                        )
                    }),
            )
            .children(counts.map(|(a, d)| plus_minus(a as u64, d as u64, &l)))
            .child(div().flex_1())
            .map(|e| {
                #[cfg(feature = "review-base")]
                let e = e.children(self.split_word(cx));
                e
            })
            .when(!url.is_empty(), |e| {
                e.child(
                    button("open-page", "Open on GitHub")
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
            .children(unsent.map(|n| {
                div()
                    .id("send-notes")
                    .h(px(28.))
                    .px_3()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .rounded(px(7.))
                    .bg(l.accent)
                    .text_color(l.on_accent)
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.9))
                    .on_click(self.sends(|| Action::SendNotes, cx))
                    .child(format!("Send {n}"))
            }))
            .children(again.map(|a| {
                button("read-again", "Read again").on_click(self.sends(
                    move || Action::Pull {
                        attachment: a.clone(),
                        again: true,
                    },
                    cx,
                ))
            }));
        let body = match state {
            Err(why) => div()
                .flex_1()
                .p_6()
                .text_color(l.faint)
                .child(why)
                .into_any_element(),
            #[cfg(feature = "review-base")]
            Ok(_) => self.pieces(),
            #[cfg(not(feature = "review-base"))]
            Ok(n) => {
                let rows = list(
                    self.diff_list.clone(),
                    cx.processor(|this, i: usize, _, cx| {
                        let store = this.store.clone();
                        store.with_state(|d| this.item(d, i, cx))
                    }),
                )
                .size_full();
                let lines = div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(rows)
                    .child(Scrollbar::vertical(&self.diff_list).id("diff-bar"));
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(n > 1, |e| e.child(self.files(cx)))
                    .child(lines)
                    .into_any_element()
            }
        };
        Some(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(head)
                .child(body)
                .into_any_element(),
        )
    }

    /// The files of the diff, at its left.
    fn files(&self, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let store = self.store.clone();
        let files = store.with_state(|d| {
            let c = match d.page.as_ref().map(|p| &p.state) {
                Some(Reading::There(c)) => c,
                _ => return Vec::new(),
            };
            let session = d.in_view().chat.session.as_str();
            let notes = |name: &str| {
                let open = |t: &&Thread| t.stands != Stands::Resolved;
                let of = d.notes.threads.iter().filter(open);
                of.filter(|t| t.session == session && t.at.file == name)
                    .count()
            };
            let lines = |at| c.lines.iter().position(|l| l.file == at);
            c.files
                .iter()
                .enumerate()
                .map(|(i, f)| (f.clone(), notes(&f.name), lines(i).unwrap_or(0)))
                .collect()
        });
        let files = files.into_iter().enumerate().map(|(i, (f, notes, line))| {
            let (folder, name) = f.name.rsplit_once('/').unwrap_or(("", &f.name));
            let (folder, name) = (folder.to_owned(), name.to_owned());
            div()
                .id(("file", i))
                .h(px(28.))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let is = |r: &Item| *r == Item::Line(line);
                    if let Some(item_ix) = this.diff_rows.iter().position(is) {
                        this.diff_list.scroll_to(ListOffset {
                            item_ix,
                            offset_in_item: px(0.),
                        });
                        cx.notify();
                    }
                }))
                .child(div().flex_none().child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(l.faint)
                        .child(folder),
                )
                .when(notes > 0, |e| {
                    e.child(icon("comment", 13.).text_color(l.accent)).child(
                        div()
                            .text_size(px(12.))
                            .text_color(l.accent)
                            .child(notes.to_string()),
                    )
                })
        });
        div()
            .id("files")
            .w(px(200.))
            .h_full()
            .flex_none()
            .p_2()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(l.line)
            .text_size(px(13.))
            .overflow_y_scroll()
            .children(files)
            .into_any_element()
    }

    fn item(&self, d: &Desk, i: usize, cx: &Context<Self>) -> AnyElement {
        let there = d.page.as_ref().and_then(|p| match &p.state {
            Reading::There(c) => Some((p, c)),
            _ => None,
        });
        let (Some((p, c)), Some(item)) = (there, self.diff_rows.get(i)) else {
            return div().into_any_element();
        };
        match item {
            Item::Line(at) if *at < c.lines.len() => self.diff_line(c, *at, &p.folded, cx),
            Item::Thread(id) => match d.notes.threads.iter().find(|t| t.id == *id) {
                Some(t) => {
                    let replies = d.notes.writing.as_ref().is_some_and(|w| w.to == Some(*id));
                    self.thread(t, replies, cx)
                }
                None => div().into_any_element(),
            },
            Item::Writing => self.note_card(false, div().child(self.writing(cx))),
            Item::Line(_) => div().into_any_element(),
        }
    }

    /// What a comment stands in, under its line.
    fn note_card(&self, quiet: bool, inner: gpui::Div) -> AnyElement {
        let l = self.look;
        let card = inner
            .w_full()
            .max_w(px(NOTE))
            .rounded(px(10.))
            .border_1()
            .border_color(l.line)
            .bg(if l.dark { l.raised } else { l.ground })
            .when(!quiet, |e| e.shadow_sm())
            .overflow_hidden()
            .text_size(px(13.))
            .line_height(px(19.));
        div()
            .w_full()
            .py(px(8.))
            .pl(px(CODE))
            .pr_4()
            .child(card)
            .into_any_element()
    }

    fn writing(&self, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        div()
            .key_context("Note")
            .child(div().px_3().pt(px(9.)).child(Textarea::new(&self.note)))
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1())
                    .child(self.word("drop-note", "Cancel", l.faint, || Action::DropNote, cx))
                    .child(self.word("keep-note", "Add", l.accent, || Action::KeepNote, cx)),
            )
            .into_any_element()
    }

    /// A word that does something.
    fn word(
        &self,
        id: impl Into<gpui::ElementId>,
        text: &'static str,
        color: gpui::Hsla,
        action: impl Fn() -> Action + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        div()
            .id(id)
            .h(px(24.))
            .px_2()
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(6.))
            .text_size(px(12.5))
            .text_color(color)
            .cursor_pointer()
            .hover(move |s| s.bg(l.hover))
            .on_click(self.sends(action, cx))
            .child(text)
            .into_any_element()
    }

    fn thread(&self, t: &Thread, replies: bool, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let id = t.id;
        if t.stands == Stands::Resolved {
            let first = t.said.first().map_or("", |s| s.text.as_str());
            let line = div()
                .px_3()
                .py(px(5.))
                .flex()
                .items_center()
                .gap_2()
                .text_color(l.faint)
                .child(icon("check", 13.).text_color(l.good))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(cheaphand_text::one_line(first)),
                )
                .child(self.word(
                    ("open", id),
                    "Open again",
                    l.faint,
                    move || Action::Resolve(id),
                    cx,
                ));
            return self.note_card(true, line);
        }
        let said = t
            .said
            .iter()
            .enumerate()
            .map(|(i, s)| self.said(t, i, s, cx));
        let said: Vec<_> = said.collect();
        let foot = match t.stands {
            Stands::Unsent => div()
                .px_2()
                .pb_2()
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .px_1()
                        .text_size(px(12.))
                        .text_color(l.faint)
                        .child("Not sent yet"),
                )
                .child(self.word(
                    ("unwrite", id),
                    "Remove",
                    l.faint,
                    move || Action::Unwrite(id),
                    cx,
                )),
            Stands::Sent => div()
                .px_3()
                .pb(px(10.))
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(12.5))
                .text_color(l.faint)
                .child(
                    div()
                        .size(px(8.))
                        .rounded_full()
                        .bg(l.accent.opacity(self.pulse())),
                )
                .child("Working on it"),
            _ => div()
                .px_2()
                .pb_2()
                .flex()
                .items_center()
                .gap_1()
                .child(div().flex_1())
                .child(self.word(
                    ("resolve", id),
                    "Resolve",
                    l.quiet,
                    move || Action::Resolve(id),
                    cx,
                ))
                .child(self.word(
                    ("reply", id),
                    "Reply",
                    l.accent,
                    move || Action::Reply(id),
                    cx,
                )),
        };
        let all = div().children(said).child(if replies {
            div()
                .border_t_1()
                .border_color(l.line)
                .child(self.writing(cx))
        } else {
            foot
        });
        self.note_card(false, all)
    }

    fn said(&self, t: &Thread, at: usize, s: &Said, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let id = t.id as usize * 1000 + at;
        div()
            .px_3()
            .pt(px(9.))
            .pb(px(7.))
            .flex()
            .gap(px(9.))
            .when(at > 0, |e| e.border_t_1().border_color(l.line))
            .child(div().pt(px(2.)).flex_none().child(
                icon(if s.agent { "bot" } else { "comment" }, 15.).text_color(if s.agent {
                    l.accent
                } else {
                    l.faint
                }),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(gpui::base::SelectableText::new(
                        ("said", id),
                        SharedString::from(s.text.clone()),
                    ))
                    .children(s.changed.clone().map(|to| {
                        let word = format!("{}:{}", to.file, to.line);
                        div()
                            .id(("changed", id))
                            .mt_1()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(12.))
                            .text_color(l.faint)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.show_line(&to, cx)))
                            .child("changed")
                            .child(
                                div()
                                    .font_family(MONO)
                                    .text_size(px(11.5))
                                    .text_color(l.accent)
                                    .child(word),
                            )
                    })),
            )
            .into_any_element()
    }

    fn diff_line(
        &self,
        c: &Changes,
        at: usize,
        folded: &[usize],
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let line = &c.lines[at];
        let row = div()
            .id(("line", at))
            .h(px(ROW))
            .w_full()
            .flex()
            .items_center();
        match line.kind {
            Kind::File => {
                let f = &c.files[line.file];
                let file = line.file;
                row.px_3()
                    .gap_2()
                    .bg(l.raised)
                    .border_t_1()
                    .border_color(l.line)
                    .text_size(px(12.5))
                    .cursor_pointer()
                    .on_click(self.sends(move || Action::FoldFile(file), cx))
                    .child(self.arrow(!folded.contains(&file)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(line.text.clone()),
                    )
                    .child(plus_minus(f.add as u64, f.del as u64, &l))
                    .into_any_element()
            }
            Kind::Place | Kind::Said => row
                .px_3()
                .bg(l.panel)
                .font_family(MONO)
                .text_size(px(11.5))
                .text_color(l.faint)
                .child(div().truncate().child(line.text.clone()))
                .into_any_element(),
            Kind::Same | Kind::Added | Kind::Removed => {
                let row = row.group("code-line").relative();
                let speak = div()
                    .id(("speak", at))
                    .absolute()
                    .left(px(80.))
                    .top(px(1.))
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .bg(l.accent)
                    .invisible()
                    .group_hover("code-line", |s| s.visible())
                    .cursor_pointer()
                    .on_click(self.sends(move || Action::Comment(at), cx))
                    .child(icon("plus", 12.).text_color(l.on_accent));
                let (sign, color, ground, more) = match line.kind {
                    Kind::Added => ("+", l.good, Some(l.added), l.added_more),
                    Kind::Removed => ("−", l.bad, Some(l.removed), l.removed_more),
                    _ => ("", l.faint, None, l.added_more),
                };
                let number = |n: Option<u32>| {
                    div()
                        .w(px(40.))
                        .flex_none()
                        .text_right()
                        .text_color(l.faint)
                        .child(n.map(|n| n.to_string()).unwrap_or_default())
                };
                row.when_some(ground, |e, g| e.bg(g))
                    .font_family(MONO)
                    .text_size(px(12.))
                    .child(number(line.old))
                    .child(number(line.new))
                    .child(
                        div()
                            .w(px(24.))
                            .flex_none()
                            .text_center()
                            .text_color(color)
                            .child(sign),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(code_of(line, &c.files[line.file].name, more, &l)),
                    )
                    .child(speak)
                    .into_any_element()
            }
        }
    }
}

/// A line of code in its colors, with what differs marked.
fn code_of(line: &Line, file: &str, more: gpui::Hsla, l: &Look) -> StyledText {
    let lang = file.rsplit_once('.').map_or("", |x| x.1);
    let mut looks = l.paint_code(lang, &line.text);
    if let Some(r) = line.differs.clone().filter(|r| !r.is_empty()) {
        let mark = HighlightStyle {
            background_color: Some(more),
            ..HighlightStyle::default()
        };
        looks = gpui::combine_highlights(looks, [(r, mark)]).collect();
    }
    StyledText::new(SharedString::from(line.text.clone())).with_highlights(looks)
}
