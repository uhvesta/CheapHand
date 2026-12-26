//! What each entry of the conversation looks like.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher};
use std::ops::Range;
use std::rc::Rc;

use cheaphand_protocol::{ContextPart, FileChange, Way};
use cheaphand_text::{count, first_line, plural, without_pastes};
use cheaphand_view::{
    Body, Brief, Call, CallState, DiffPainter, Entry, Pill, Shown, Summed, Table, clean, lang_of,
    plain_command, tail_lines, turn_line,
};
use gpui::base::text::TextView;
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString,
    TextStyleRefinement, Window, div, px, relative,
};

use super::copying::{plain, talk_area};
use super::panel::plus_minus;
use super::reach::Reach as _;
use super::talk::WIDE;
use super::{Click, Shell, icon, open_page};
use crate::beside::{Stands, What};
use crate::desk::{Action, Do};
use crate::look::{Look, MONO, ring};
use crate::marks::{Marks, Row, Words, page_text};

/// Lines of output that show while a command runs or after it failed, and of one that is opened.
const FEW: usize = 5;
const MOST: usize = 400;
/// Lines of a diff worth laying out.
const MOST_DIFF: usize = 1500;

/// Text that can be marked along with the rest of the conversation. The next one that is made is the
/// next one to read.
pub(super) fn text(marks: &Marks, t: impl Into<SharedString>, color: Hsla) -> Words {
    marks.words(t).style(TextStyleRefinement {
        color: Some(color),
        ..TextStyleRefinement::default()
    })
}

/// The same in the font for code.
pub(super) fn mono(marks: &Marks, t: impl Into<SharedString>, color: Hsla) -> Words {
    marks.words(t).style(TextStyleRefinement {
        color: Some(color),
        font_family: Some(MONO.into()),
        font_size: Some(px(12.5).into()),
        line_height: Some(px(19.).into()),
        ..TextStyleRefinement::default()
    })
}

type Looks = Vec<(Range<usize>, HighlightStyle)>;

/// Each with what tells whether it still is what it was.
type Kept<K, V> = HashMap<K, (u64, V)>;

/// The colors of code, by the entry that it is in and which part of that. A window is drawn many
/// times while an answer comes, and what is open in it stays the same.
#[derive(Default)]
pub(super) struct Colored {
    code: RefCell<Kept<(u64, usize), Rc<Looks>>>,
    diffs: RefCell<Kept<u64, Diff>>,
}

/// The pieces of a diff, each with its colors, and how many lines are left out.
type Diff = Rc<(Vec<(Kind, SharedString, Looks)>, usize)>;

impl Colored {
    /// More of them than anybody has open.
    const MOST: usize = 200;

    /// Tells whether it is still the same code.
    fn sum(lang: &str, code: &str) -> u64 {
        BuildHasherDefault::<DefaultHasher>::default().hash_one((lang, code))
    }

    pub fn forget(&self) {
        self.code.borrow_mut().clear();
        self.diffs.borrow_mut().clear();
    }
}

fn color_of(s: CallState, l: &Look) -> Hsla {
    match s {
        CallState::Asking => l.warn,
        CallState::Running => l.accent,
        CallState::Done => l.faint,
        CallState::Failed | CallState::Denied => l.bad,
    }
}

pub(super) fn picture_of(tool: &str) -> &'static str {
    match tool {
        "read" => "file",
        "edit" | "write" => "pen",
        "bash" | "!" => "terminal",
        "agent" => "bot",
        "ask" => "note",
        _ => "gear",
    }
}

/// The room over a part of an answer that begins with a heading of this level, or with none. It is
/// what the text view leaves between the two when they are one.
fn gap_over(level: usize) -> f32 {
    let (size, room): (f32, f32) = match level {
        1 => (1.8, 1.1),
        2 => (4. / 3., 1.6),
        3 => (17. / 15., 1.4),
        4 => (1., 1.4),
        5 => (14. / 15., 1.4),
        6 => (13. / 15., 1.4),
        _ => return 12.,
    };
    (14. * size * room).max(12.)
}

impl Shell {
    /// The entry at `at`, with the room above it.
    pub(super) fn entry(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.entry_of(at, window, cx)
    }

    /// The same in the conversation beside it.
    pub(super) fn entry_beside(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.at_beside = true;
        let e = self.entry_of(at, window, cx);
        self.at_beside = false;
        e
    }

    fn entry_of(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.clone();
        let beside = self.at_beside;
        store.with_state(|d| {
            let t = d.in_view();
            self.at_side = beside && matches!(&t.beside, Some(b) if b.what == What::Side);
            self.asking = t
                .kids
                .iter()
                .filter(|k| t.stands(k) == Stands::Asks)
                .map(|k| k.call.clone())
                .collect();
            let (front, c) = match &t.beside {
                Some(b) if beside => (b.id, &b.chat),
                None if beside => return div().into_any_element(),
                _ => (t.id, &t.chat),
            };
            let pane = self.panes.entry(front).or_default();
            let here = at;
            let (at, part) = pane.item(at).unwrap_or((usize::MAX, 0));
            let Some(e) = c.entries.get(at) else {
                return div().into_any_element();
            };
            let row = Row {
                at: here,
                key: e.key,
                part,
            };
            self.marks.row(talk_area(front), row);
            let piece = pane.part(e.key, part);
            let ends = piece.as_ref().is_none_or(|(_, of)| part + 1 == *of);
            if c.is_shared(at, false) {
                return div().into_any_element();
            }
            let block = part == 0 && e.folds();
            self.drawn
                .replace(block.then(|| pane.handle(e.key, window, cx)));
            let n = c.sharing(at, false);
            let last = ends && at + n == c.entries.len();
            let news = c.news();
            let new = part == 0
                && news.is_some()
                && c.entries[at..at + n].iter().any(|e| Some(e.key) == news);
            let near = at > 0 && e.call().is_some() && c.entries[at - 1].call().is_some();
            let inner = match e.call() {
                Some(call) if n > 1 => {
                    let b = c.shared_line(at, n);
                    self.brief(e.key, &b, call, false, cx).into_any_element()
                }
                _ => match (&e.body, &piece) {
                    (Body::Answer(t), Some((p, _))) => {
                        self.answer(front, e, &t[p.range.clone()], (part, p.is), ends, cx)
                    }
                    _ => self.body(front, e, c.shown(at, false), cx),
                },
            };
            let inner = div().child(inner).children(self.ways(c.way_on(e.key), cx));
            let inner = if ends {
                self.with_cost(inner, e, c.cost(e))
            } else {
                inner
            };
            let above = match &piece {
                // As much as between the paragraphs of one text.
                Some((p, _)) if part > 0 => gap_over(p.level),
                _ if near => 2.,
                _ => 14.,
            };
            let open = block && c.shown(at, false) == Shown::All;
            let span = open.then(|| self.span(front, e.key)).flatten();
            let sought = self.panes.get(&front).and_then(|p| p.sought) == Some((e.key, part));
            let l = self.look;
            div()
                .w_full()
                .flex()
                .justify_center()
                .relative()
                .children(span)
                .child(
                    div()
                        .w_full()
                        .max_w(px(WIDE))
                        .px(px(24.))
                        .pt(px(above))
                        .when(last, |e| e.pb(px(20.)))
                        .when(new, |e| {
                            e.child(div().mb(px(14.)).h(px(1.)).bg(l.accent.opacity(0.6)))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .rounded(px(8.))
                                .when(sought, |e| e.border_1().border_color(l.accent).p_2())
                                .child(inner),
                        ),
                )
                .into_any_element()
        })
    }

    fn body(&mut self, talk: u64, e: &Entry, shown: Shown, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let key = e.key;
        let open = shown == Shown::All;
        match &e.body {
            Body::Hello => div().into_any_element(),
            Body::User(t) => div()
                .flex()
                .justify_end()
                .child(
                    div()
                        .max_w(relative(0.85))
                        .px(px(14.))
                        .py(px(9.))
                        .rounded(px(12.))
                        .bg(l.raised)
                        .child(if e.folds() {
                            self.said(e, open, cx)
                        } else {
                            text(&self.marks, clean(t).into_owned(), l.text).into_any_element()
                        }),
                )
                .when(e.waits, |b| {
                    let line = div()
                        .text_size(px(11.5))
                        .text_color(l.faint)
                        .child("Read at the next step");
                    b.flex_col().items_end().gap_1().child(line)
                })
                .into_any_element(),
            Body::Answer(t) => self.answer(talk, e, t, (0, e.rev), true, cx),
            Body::Thinking(t) => self.thinking(e, t, open, cx),
            Body::Call(c) => self.call(e, c, shown, cx),
            Body::Note(t) => self.remark("note", l.faint, l.quiet, t),
            Body::Error(t) => self.remark("warning", l.bad, l.text, t),
            Body::Changed { files, .. } => self.changed(key, files, cx),
            Body::Summary { head, text } => {
                let row = self.line(key, "note", l.faint, open, cx).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(l.quiet)
                        .child(self.marks.words(head.clone()).leads()),
                );
                let whole = open.then(|| {
                    let whole = div().pl(px(28.)).child(self.formatted(talk, e, text, cx));
                    self.closes((key, 0), whole, cx)
                });
                div().child(row).children(whole).into_any_element()
            }
            Body::Pill(p) => self.pill_entry(talk, e, p, open, true, cx),
            Body::Compacted(s) => self.compacted(talk, e, s, open, cx),
            Body::Aside { question, answer } => {
                let asked = without_pastes(question).into_owned();
                let asked = text(&self.marks, asked, l.accent);
                let reply = if answer.is_empty() {
                    text(&self.marks, "…", l.faint).into_any_element()
                } else {
                    self.formatted(talk, e, answer, cx).into_any_element()
                };
                div()
                    .p_3()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(l.line)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(asked)
                    .child(reply)
                    .into_any_element()
            }
            Body::Context {
                parts,
                loaded,
                limit,
                compact_at,
                profile,
            } => self
                .context(parts, loaded, *limit, *compact_at, profile)
                .into_any_element(),
            Body::Usage(t) => self.usage(t).into_any_element(),
        }
    }

    /// The end of a turn with what that took: always where the setting says so, and otherwise in
    /// the room under it while the pointer is there.
    fn with_cost(&self, inner: gpui::Div, e: &Entry, always: Option<String>) -> gpui::Div {
        let l = self.look;
        let line = |t: String| {
            div()
                .text_size(px(11.5))
                .line_height(px(14.))
                .text_color(l.faint)
                .child(t)
        };
        match (always, &e.cost) {
            (Some(t), _) => inner.child(line(t).pt(px(6.))),
            (None, Some(used)) => {
                let group = SharedString::from(format!("turn-{}", e.key));
                let shown = line(turn_line(used))
                    .absolute()
                    .left_0()
                    .bottom(px(-14.))
                    .invisible()
                    .group_hover(group.clone(), |s| s.visible());
                inner.relative().group(group).child(shown)
            }
            (None, None) => inner,
        }
    }

    /// What helps against an error, to press.
    fn ways(&self, way: Way, cx: &Context<Self>) -> Option<gpui::Div> {
        let l = self.look;
        let one = |command: &'static str, name: &'static str, first: bool| {
            div()
                .id(SharedString::from(format!("way-{command}")))
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .text_size(px(12.5))
                .cursor_pointer()
                .map(|e| {
                    if first {
                        e.bg(l.accent).text_color(l.on_accent)
                    } else {
                        e.border_1()
                            .border_color(l.line)
                            .hover(move |s| s.bg(l.hover))
                    }
                })
                .on_click(self.does(Do::Slash(command.to_owned()), cx))
                .reach_on(if first { l.on_accent } else { l.accent })
                .child(name)
        };
        let help = match way {
            Way::None => return None,
            Way::Retry => None,
            Way::Login => Some("Sign in"),
            Way::Model => Some("Pick a model"),
            Way::Compact => Some("Make room"),
        };
        let row = div().pl(px(28.)).pt(px(8.)).flex().gap(px(8.));
        Some(
            row.children(help.map(|name| one(way.command(), name, true)))
                .child(one("retry", "Try again", help.is_none())),
        )
    }

    /// An answer, or a part of one. The last has what can be done with it under it.
    fn answer(
        &mut self,
        talk: u64,
        e: &Entry,
        t: &str,
        part: (usize, u64),
        ends: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let key = e.key;
        let said = self.markdown(talk, (key, part.0), part.1, t, cx);
        if !self.at_side || e.live || !ends {
            return said.into_any_element();
        }
        let over = self.sends(move || Action::SendOver(key), cx);
        div()
            .child(said)
            .child(
                div().mt_1().flex().child(
                    div()
                        .id(("send-over", key))
                        .text_size(px(12.))
                        .text_color(l.faint)
                        .cursor_pointer()
                        .hover(move |s| s.text_color(l.accent))
                        .on_click(over)
                        .child("Send to the session"),
                ),
            )
            .into_any_element()
    }

    /// What tells of a summary, and the summary once it is opened.
    fn compacted(
        &mut self,
        talk: u64,
        e: &Entry,
        s: &Summed,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let key = e.key;
        let (head, new, [begins, command, ends]) = s.lines();
        let row = self
            .line(key, "note", l.accent, open, cx)
            .child(div().flex_1().text_color(l.quiet).child(head));
        let more = div()
            .id(("compacted", key))
            .ml(px(8.))
            .pl(px(19.))
            .border_l_1()
            .border_color(l.line)
            .text_size(px(12.5))
            .text_color(l.faint)
            .cursor_pointer()
            .on_click(own(self.folds(key, cx)))
            .child(new)
            .child(
                div()
                    .flex()
                    .child(begins)
                    .child(div().text_color(l.accent).child(command))
                    .child(ends),
            );
        let whole = open.then(|| {
            let text = self.formatted(talk, e, &s.text, cx);
            let whole = div().mt(px(10.)).pl(px(28.)).child(text);
            self.closes((key, 0), whole, cx)
        });
        let entry = div().child(row).child(more).children(whole);
        entry.into_any_element()
    }

    /// The line that stands for what was put aside, and what it holds once it is opened.
    fn pill_entry(
        &mut self,
        talk: u64,
        e: &Entry,
        p: &Pill,
        open: bool,
        top: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let key = e.key;
        let held = format!("{} tokens put aside", count(p.before));
        let word = |id: &'static str, name: &'static str, it: Do| {
            div()
                .id((id, key))
                .flex_none()
                .text_size(px(12.))
                .text_color(l.faint)
                .cursor_pointer()
                .hover(move |s| s.text_color(l.text))
                .on_click(self.does(it, cx))
                .child(name)
        };
        let line = div()
            .h(px(28.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                self.as_block(div().id(("pill", key)))
                    .h(px(26.))
                    .min_w_0()
                    .pl(px(8.))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded_full()
                    .bg(l.accent.opacity(0.1))
                    .text_size(px(13.))
                    .text_color(l.accent)
                    .cursor_pointer()
                    .hover(move |s| s.bg(l.accent.opacity(0.17)))
                    .on_click(own(self.folds(key, cx)))
                    .child(icon("pill", 14.).text_color(l.accent))
                    .child(div().min_w_0().truncate().child(p.head())),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.))
                    .text_color(l.faint)
                    .child(held),
            )
            .when(open && top, |e| {
                let id = p.id.clone();
                e.child(word("pill-copy", "Copy", Do::CopyEntry(key)))
                    .child(word("pill-back", "Uncompact", Do::Uncompact(id)))
            });
        let inner = open.then(|| {
            let body = div()
                .mt_2()
                .ml(px(12.))
                .pl(px(16.))
                .py_1()
                .border_l_2()
                .border_color(l.accent.opacity(0.25))
                .flex()
                .flex_col()
                .gap(px(10.));
            let Some(inner) = &p.inner else {
                return body.child(faint("Reading it…".to_owned(), &l));
            };
            let mut rows = Vec::new();
            for e in inner {
                let open = e.open == Some(true);
                let row = match &e.body {
                    Body::Pill(p) => self.pill_entry(talk, e, p, open, false, cx),
                    _ => {
                        let shown = if open { Shown::All } else { Shown::Line };
                        self.body(talk, e, shown, cx)
                    }
                };
                let span = open.then(|| self.span(talk, e.key)).flatten();
                rows.push(div().relative().children(span).child(row));
            }
            body.children(rows)
        });
        let inner = inner.map(|e| self.closes((key, 0), e, cx));
        div().child(line).children(inner).into_any_element()
    }

    /// Markdown.
    fn formatted(&mut self, talk: u64, e: &Entry, t: &str, cx: &mut Context<Self>) -> AnyElement {
        self.markdown(talk, (e.key, 0), e.rev, t, cx)
    }

    /// The same for what may be a part of an entry.
    fn markdown(
        &mut self,
        talk: u64,
        key: (u64, usize),
        rev: u64,
        t: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let pane = self.panes.entry(talk).or_default();
        if self.marks.is_asking() {
            // One that is out of view isn't kept for this.
            let says = match pane.texts.get(&key).filter(|k| k.rev == rev) {
                Some(k) => page_text(&k.state, cx),
                None => plain(t, cx),
            };
            self.marks.says(says);
            return div().into_any_element();
        }
        let state = pane.text(key, rev, t, cx);
        let view = TextView::new(&state)
            // It would mark its text by itself as well.
            .selectable(false)
            .code_block_actions(move |block, _, _| {
                let code = block.code();
                div()
                    .id("copy-code")
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(l.hover))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let item = gpui::ClipboardItem::new_string(code.to_string());
                        cx.write_to_clipboard(item);
                    })
                    .child(icon("copy", 14.).text_color(l.faint))
            })
            .on_link_click(|url, _, _, cx| {
                cx.stop_propagation();
                open_page(url, cx);
            });
        let (page, marked) = self.marks.page(&state, view, cx);
        if let Some(k) = self
            .panes
            .get_mut(&talk)
            .and_then(|p| p.texts.get_mut(&key))
        {
            k.mark(marked, l.marked(), cx);
        }
        page.into_any_element()
    }

    /// The row of something that folds, up to where its words begin.
    fn line(
        &self,
        key: u64,
        picture: &'static str,
        color: Hsla,
        open: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.line_to(key, picture, color, open, self.folds(key, cx))
    }

    /// What a click on a block does that opens in its place.
    pub(super) fn folds(&self, key: u64, cx: &Context<Self>) -> Click {
        let beside = self.at_beside;
        Box::new(cx.listener(move |this, _: &ClickEvent, window, cx| {
            let pane = this.store.with_state(|d| {
                let t = d.in_view();
                let b = t.beside.as_ref().filter(|_| beside);
                b.map_or(t.id, |b| b.id)
            });
            if let Some(p) = this.panes.get_mut(&pane) {
                p.hold();
            }
            let it = Do::Fold(key);
            let a = if beside {
                Action::DoBeside(it)
            } else {
                Action::Do(it)
            };
            this.send(a, window, cx);
        }))
    }

    /// The first thing to press of the entry that is drawn has the keys for it.
    pub(super) fn as_block(&self, e: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        match self.drawn.borrow_mut().take() {
            Some(f) => e
                .key_context("Block")
                .track_focus(&f)
                .focus_visible(move |s| s.shadow(ring(l.accent))),
            None => e,
        }
    }

    /// The same for something that a click does something else to.
    fn line_to(
        &self,
        key: u64,
        picture: &'static str,
        color: Hsla,
        open: bool,
        click: Click,
    ) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        self.as_block(div().id(("fold", key)))
            .group("fold")
            .h(px(28.))
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(7.))
            .text_size(px(13.))
            .cursor_pointer()
            .hover(move |s| s.bg(l.raised))
            .on_click(own(click))
            .child(icon(picture, 16.).text_color(color).ml(px(4.)))
            .when(open, |e| e.bg(l.raised))
    }

    fn remark(&self, picture: &'static str, color: Hsla, words: Hsla, t: &str) -> AnyElement {
        div()
            .flex()
            .gap(px(8.))
            .text_size(px(13.))
            .line_height(px(20.))
            .child(icon(picture, 16.).text_color(color).ml(px(4.)).mt(px(2.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text(&self.marks, clean(t).into_owned(), words)),
            )
            .into_any_element()
    }

    fn thinking(&self, e: &Entry, t: &str, open: bool, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let t = clean(t.trim()).replace("**", "");
        // The latest line while it thinks, and how it began afterwards.
        let shown = if e.live {
            t.rsplit('\n').next().unwrap_or_default().to_owned()
        } else {
            first_line(&t, 300)
        };
        let row = self.line(e.key, "chevron-right", l.faint, open, cx).child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(l.faint)
                .italic()
                .map(|d| {
                    if open {
                        d.child("Thinking")
                    } else if shown.is_empty() {
                        d.child("Thinking…")
                    } else {
                        d.child(self.marks.words(shown).leads())
                    }
                }),
        );
        let whole = open.then(|| {
            let look = TextStyleRefinement {
                color: Some(l.quiet),
                font_style: Some(FontStyle::Italic),
                ..TextStyleRefinement::default()
            };
            let whole = div()
                .pl(px(28.))
                .py_1()
                .text_size(px(13.))
                .line_height(px(20.))
                .child(self.marks.words(t).style(look));
            self.closes((e.key, 0), whole, cx)
        });
        div().child(row).children(whole).into_any_element()
    }

    /// A call on its line, and under it as much as shows.
    fn call(&self, e: &Entry, c: &Call, shown: Shown, cx: &Context<Self>) -> AnyElement {
        let key = e.key;
        let l = self.look;
        let open = shown == Shown::All;
        let row = self.brief(key, &c.brief(), c, open, cx);
        if let Some(pieces) = c.laid().filter(|_| !open && !self.at_beside) {
            let card = self.laid_out_card(key, &pieces, cx);
            return div().child(row).child(card).into_any_element();
        }
        // What a sub-agent does shows once it is opened.
        if shown == Shown::Line || c.is_agent() {
            return row.into_any_element();
        }
        let (body, _) = c.result();
        let mut under = Vec::new();
        let command = plain_command(&c.args).into_owned();
        let known = matches!(c.tool.as_str(), "read" | "edit" | "write");
        if open && !known && (c.is_shell() || command.chars().count() > 80) {
            let shell = if c.is_shell() { "sh" } else { "" };
            let command = self.in_colors((key, 1), shell, command);
            under.push(command.into_any_element());
        }
        let lang = c.lang();
        if c.is_diff() || (open && c.shows_diff()) {
            let diff = self.diff(key, body, &lang).into_any_element();
            let diff = if open {
                self.closes((key, 0), diff, cx)
            } else {
                diff
            };
            return div().child(row).child(diff).into_any_element();
        }
        let most = if open { MOST } else { FEW };
        if !body.trim().is_empty() {
            let rows = clean(body.trim_end());
            let (tail, hidden) = tail_lines(&rows, most);
            if hidden > 0 {
                let more = format!("… {} above", cheaphand_view::lines_of(hidden, &rows));
                under.push(faint(more, &l));
            }
            // What the tool says of the part that it read isn't the file's.
            let (tail, part) = match tail.rsplit_once('\n') {
                Some((code, t)) if !lang.is_empty() && t.starts_with("[lines ") => (code, Some(t)),
                _ => (tail, None),
            };
            let shown = self.in_colors((key, 0), &lang, tail.to_owned());
            under.push(shown.into_any_element());
            under.extend(part.map(|t| faint(t.to_owned(), &l)));
        }
        div()
            .child(row)
            .when(!under.is_empty(), |e| {
                let under = div()
                    .ml(px(28.))
                    .mt_1()
                    .mb_2()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(l.raised)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .children(under);
                e.child(if open {
                    self.closes((key, 0), under, cx)
                } else {
                    under.into_any_element()
                })
            })
            .into_any_element()
    }

    /// What a call did, on one line.
    fn brief(
        &self,
        key: u64,
        b: &Brief,
        c: &Call,
        open: bool,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let l = self.look;
        let asks = c.is_agent() && self.asking.contains(&c.id);
        let sent = c.sent();
        let color = match c.state {
            _ if asks => l.warn,
            _ if c.session.is_some() || sent.is_some() => l.faint,
            CallState::Running => l.accent.opacity(self.pulse()),
            s => color_of(s, &l),
        };
        let picture = match b.verb.as_ref() {
            _ if c.session.is_some() => "session",
            _ if sent.is_some() => "pull",
            "Laid out" => "session",
            "Progress" => "check",
            _ if c.is_agent() => picture_of(&c.tool),
            "" => picture_of(&c.tool),
            "Read" | "Reading" => "file",
            _ => "pen",
        };
        let opens = c.is_agent() || c.session.is_some() || sent.is_some();
        let code = b.verb.is_empty() && !opens && c.tool != "ask";
        let bad = matches!(c.state, CallState::Failed | CallState::Denied);
        let shown = self.agent.as_ref() == Some(&c.id);
        let line = if let Some(m) = &c.session {
            let to = m.id.clone();
            let click = self.sends(move || Action::Visit(to.clone()), cx);
            self.line_to(key, picture, color, false, click)
        } else if let Some((title, _)) = sent {
            let click = self.sends(move || Action::ReviewNamed(title.clone()), cx);
            self.line_to(key, picture, color, false, click)
        } else if c.is_agent() {
            // It is a session of its own, or opens beside this one and closes again.
            let to = if shown {
                Action::Beside(None)
            } else {
                self.store.with_state(|d| d.to_handed(&c.id))
            };
            let click = self.sends(move || to.clone(), cx);
            self.line_to(key, picture, color, open || shown, click)
        } else {
            self.line(key, picture, color, open, cx)
        };
        line.when(!b.verb.is_empty(), |e| {
            let verb = self.marks.words(b.verb.to_string()).leads();
            e.child(div().flex_none().text_color(l.faint).child(verb))
        })
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(code, |e| e.font_family(MONO).text_size(px(12.5)))
                // It leads somewhere, which shows before the pointer is there.
                .when(opens, |e| {
                    e.border_b_1().border_color(l.faint.opacity(0.55))
                })
                .child(self.marks.words(b.what.clone()).leads().beside()),
        )
        .when(opens, |e| {
            e.child(icon("chevron-right", 11.).text_color(l.faint).ml(px(-4.)))
        })
        .children(
            b.change
                .map(|(add, del)| plus_minus(add as u64, del as u64, &l)),
        )
        .child(
            div()
                .flex_1()
                .min_w(relative(if b.note.is_empty() { 0. } else { 0.25 }))
                .truncate()
                .pr_2()
                .text_size(px(12.))
                .text_color(match () {
                    () if bad => l.bad,
                    () if asks || c.state == CallState::Asking => l.warn,
                    () => l.faint,
                })
                .map(|d| {
                    if asks {
                        d.child("waits for you")
                    } else {
                        d.child(self.marks.words(b.note.clone()).leads().beside())
                    }
                }),
        )
    }

    /// What a turn changed. A click shows the diff on a page of its own.
    fn changed(&self, key: u64, files: &[FileChange], cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let (add, del) = files
            .iter()
            .fold((0, 0), |(a, d), f| (a + f.add, d + f.del));
        let names: Vec<_> = files
            .iter()
            .take(30)
            .map(|f| {
                let path = plain_command(&f.path).replace('\n', "↵");
                match f.kind.as_str() {
                    "added" => format!("{path} (new)"),
                    "deleted" => format!("{path} (deleted)"),
                    _ => path,
                }
            })
            .collect();
        self.as_block(div().id(("changed", key)))
            .h(px(36.))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(9.))
            .border_1()
            .border_color(l.line)
            .text_size(px(13.))
            .cursor_pointer()
            .hover(move |s| s.bg(l.raised))
            .on_click(own(self.sends(move || Action::Changes(key), cx)))
            .child(icon("diff", 15.).text_color(l.accent))
            .child(div().flex_none().child({
                let t = format!("{} changed", plural(files.len(), "file"));
                self.marks.words(t).leads()
            }))
            .child(plus_minus(add, del, &l))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(l.faint)
                    .child(self.marks.words(names.join(", ")).leads().beside()),
            )
            .child(div().flex_none().text_color(l.accent).child("View diff"))
            .into_any_element()
    }

    /// What fills the context, each kind with a bar as long as its share.
    fn context(
        &self,
        parts: &[ContextPart],
        loaded: &[ContextPart],
        limit: u64,
        compact_at: u64,
        profile: &str,
    ) -> impl IntoElement + use<> {
        let l = self.look;
        let used: u64 = parts.iter().map(|p| p.tokens).sum();
        let share = (used * 100).checked_div(limit).unwrap_or(0);
        let mut head = format!(
            "{} of {} tokens in use, {share}%.",
            count(used),
            count(limit)
        );
        if compact_at > 0 && compact_at < limit {
            head.push_str(&format!(" It is summarized at {}.", count(compact_at)));
        }
        // All of a row is all that there is room for.
        let most = limit.max(used).max(1);
        div()
            .p_3()
            .rounded(px(10.))
            .border_1()
            .border_color(l.line)
            .text_size(px(13.))
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .pb_1()
                    .text_color(l.quiet)
                    .child(self.marks.words(head)),
            )
            .children(parts.iter().map(|p| {
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(150.))
                            .flex_none()
                            .truncate()
                            .child(self.marks.words(p.name.clone())),
                    )
                    .child(
                        div()
                            .w(px(56.))
                            .flex_none()
                            .text_right()
                            .text_color(l.quiet)
                            .child(self.marks.words(count(p.tokens)).beside()),
                    )
                    .child(
                        div().flex_1().rounded(px(4.)).bg(l.raised).child(
                            div()
                                .h(px(8.))
                                .rounded(px(4.))
                                .bg(l.accent)
                                .min_w(px(2.))
                                .w(relative(p.tokens as f32 / most as f32)),
                        ),
                    )
            }))
            .when(!profile.is_empty(), |e| {
                let text = format!("Its prompt and tools are those of the profile \"{profile}\".");
                e.child(
                    div()
                        .pt_1()
                        .text_color(l.faint)
                        .child(self.marks.words(text)),
                )
            })
            .when(!loaded.is_empty(), |e| {
                let row = |p: &ContextPart| {
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            div()
                                .w(px(260.))
                                .truncate()
                                .child(self.marks.words(p.name.clone())),
                        )
                        .child(
                            div()
                                .w(px(56.))
                                .text_right()
                                .text_color(l.quiet)
                                .child(self.marks.words(count(p.tokens)).beside()),
                        )
                };
                let head = "In every request, about:";
                let head = self.marks.words(head);
                e.child(div().pt_2().pb_1().text_color(l.quiet).child(head))
                    .children(loaded.iter().map(row))
            })
    }
}

impl Shell {
    /// Code in the colors of its language, or like the rest without one.
    pub(super) fn in_colors(&self, of: (u64, usize), lang: &str, code: String) -> Words {
        let l = self.look;
        if lang.is_empty() {
            return mono(&self.marks, code, l.quiet);
        }
        let mut all = self.colored.code.borrow_mut();
        if all.len() > Colored::MOST {
            all.clear();
        }
        let sum = Colored::sum(lang, &code);
        let looks = if let Some(c) = all.get(&of).filter(|c| c.0 == sum) {
            c.1.clone()
        } else {
            let looks = Rc::new(l.paint_code(lang, &code));
            all.insert(of, (sum, looks.clone()));
            looks
        };
        mono(&self.marks, code, l.text).looks(looks.iter().cloned())
    }

    /// A diff of files in the language `lang`, unless they are named in it.
    fn diff(&self, key: u64, diff: &str, lang: &str) -> impl IntoElement + use<> {
        let mut all = self.colored.diffs.borrow_mut();
        if all.len() > Colored::MOST {
            all.clear();
        }
        let sum = Colored::sum(lang, diff);
        let kept = all.get(&key).filter(|d| d.0 == sum);
        let pieces = if let Some(d) = kept {
            d.1.clone()
        } else {
            let pieces = Rc::new(diff_pieces(diff, lang, &self.look));
            all.insert(key, (sum, pieces.clone()));
            pieces
        };
        draw_diff(&self.marks, &pieces, &self.look)
    }

    /// What the session used, with a column for each figure.
    fn usage(&self, t: &Table) -> impl IntoElement + use<> {
        let l = self.look;
        let figure = |text: String, color: Hsla| {
            div()
                .w(px(64.))
                .flex_none()
                .text_right()
                .text_color(color)
                .child(self.marks.words(text).beside())
        };
        let free = t.free;
        let mut body = div()
            .p_3()
            .rounded(px(10.))
            .border_1()
            .border_color(l.line)
            .text_size(px(13.))
            .flex()
            .flex_col()
            .gap_1();
        for (i, (title, rows)) in t.parts.iter().enumerate() {
            let head = div()
                .flex()
                .gap_2()
                .when(i > 0, |e| e.pt_2())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(l.quiet)
                        .child(self.marks.words(title.clone())),
                )
                // The figures say what they are once.
                .when(i == 0, |e| {
                    e.when(!free, |e| e.child(figure("credits".into(), l.faint)))
                        .child(figure("tokens in".into(), l.faint))
                        .child(figure("out".into(), l.faint))
                });
            body = body.child(head).children(rows.iter().map(|r| {
                div()
                    .flex()
                    .gap_2()
                    .when(r.sum, |e| {
                        e.pt_1()
                            .border_t_1()
                            .border_color(l.line)
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .pl(px(14. * r.depth as f32))
                            .when(r.depth > 0, |e| e.text_color(l.quiet))
                            .child(self.marks.words(r.name.clone())),
                    )
                    .when(!free, |e| e.child(figure(r.cost.clone(), l.text)))
                    .child(figure(r.input.clone(), l.quiet))
                    .child(figure(r.output.clone(), l.quiet))
            }));
        }
        body.children(t.remarks.iter().map(|r| {
            div()
                .pt_1()
                .text_color(l.faint)
                .child(self.marks.words(r.clone()))
        }))
    }
}

/// A click that isn't one on what is around it as well.
pub(super) fn own(
    click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
    move |e, window, cx| {
        cx.stop_propagation();
        click(e, window, cx);
    }
}

fn faint(t: String, l: &Look) -> AnyElement {
    div()
        .text_size(px(12.))
        .text_color(l.faint)
        .child(t)
        .into_any_element()
}

/// What the lines of a part of a diff are.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Name,
    Hunk,
    Head,
    Same,
    Added,
    Removed,
}

/// Takes a diff apart: lines of a kind that follow each other are one piece.
fn diff_pieces(diff: &str, lang: &str, l: &Look) -> (Vec<(Kind, SharedString, Looks)>, usize) {
    const HEADERS: [&str; 7] = [
        "new file",
        "deleted file",
        "rename from",
        "rename to",
        "Binary files",
        "old mode",
        "new mode",
    ];
    let mut pieces: Vec<(Kind, String, Looks)> = Vec::new();
    let mut painter = DiffPainter::new(lang);
    // Until its first change a file's part is headers, of which its names are enough.
    let mut head = true;
    let diff = clean(diff);
    let mut lines = diff.lines();
    for line in lines.by_ref().take(MOST_DIFF) {
        let (kind, line) = if let Some(names) = line.strip_prefix("diff --git ") {
            head = true;
            let name = names.rsplit_once(" b/").map_or(names, |x| x.1);
            painter = DiffPainter::new(lang_of(name));
            (Kind::Name, name)
        } else if line.starts_with("@@") {
            head = false;
            painter.hunk();
            (Kind::Hunk, line)
        } else if head {
            if !HEADERS.iter().any(|h| line.starts_with(h)) {
                continue;
            }
            (Kind::Head, line)
        } else {
            match line.as_bytes().first() {
                Some(b'+') => (Kind::Added, line),
                Some(b'-') => (Kind::Removed, line),
                _ => (Kind::Same, line),
            }
        };
        let looks = match kind {
            Kind::Name => vec![(
                0..line.len(),
                HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    ..HighlightStyle::default()
                },
            )],
            Kind::Hunk | Kind::Head => Vec::new(),
            Kind::Same | Kind::Added | Kind::Removed => {
                let mark = match kind {
                    Kind::Added => Some(l.good),
                    Kind::Removed => Some(l.bad),
                    _ => None,
                };
                let mark = mark.map(|c| (0..1, HighlightStyle::color(c)));
                let code = l.paint_pieces(painter.line(line));
                mark.into_iter().chain(code).collect()
            }
        };
        match pieces.last_mut() {
            Some((k, t, all)) if *k == kind && !matches!(kind, Kind::Name | Kind::Hunk) => {
                t.push('\n');
                let at = t.len();
                t.push_str(line);
                all.extend(
                    looks
                        .into_iter()
                        .map(|(r, s)| (r.start + at..r.end + at, s)),
                );
            }
            _ => pieces.push((kind, line.to_owned(), looks)),
        }
    }
    let shown = pieces.into_iter().map(|(k, t, looks)| (k, t.into(), looks));
    (shown.collect(), lines.count())
}

fn draw_diff(marks: &Marks, pieces: &Diff, l: &Look) -> impl IntoElement + use<> {
    let more = pieces.1;
    let l = *l;
    let pieces = pieces.clone();
    let shown = (0..pieces.0.len()).map(move |i| {
        let (kind, t, looks) = &pieces.0[i];
        let kind = *kind;
        let (color, ground) = match kind {
            Kind::Hunk => (l.accent, None),
            Kind::Head => (l.faint, None),
            Kind::Name | Kind::Same => (l.text, None),
            Kind::Added => (l.text, Some(l.added)),
            Kind::Removed => (l.text, Some(l.removed)),
        };
        div()
            .px_3()
            .when(kind == Kind::Name, |e| {
                e.pt_2()
                    .pb_1()
                    .when(i > 0, |e| e.mt_2().border_t_1().border_color(l.line))
            })
            .when_some(ground, |e, g| e.bg(g))
            .child(mono(marks, t.clone(), color).looks(looks.iter().cloned()))
    });
    let shown: Vec<_> = shown.collect();
    div()
        .ml(px(28.))
        .mt_1()
        .pb_2()
        .rounded(px(8.))
        .border_1()
        .border_color(l.line)
        .overflow_hidden()
        .children(shown)
        .when(more > 0, |e| {
            e.child(
                div()
                    .px_3()
                    .child(faint(format!("… {}", plural(more, "more line")), &l)),
            )
        })
}
