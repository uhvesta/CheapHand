//! Long texts that are pasted into a message box, where a pill stands for each: in the box, on a
//! card over it, and in the conversation.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use cheaphand_text::{LONG_PASTE, file_word, lines_of, plural, without_paths};
use cheaphand_view::{Chat, Entry, Painted, clean, guess};
use gpui::base::Textarea;
use gpui::base::input::{
    Backspace, Copy, Cut, DeleteToBeginningOfLine, DeleteToPreviousWordStart, InlineToken,
    InputContent, Paste, TextareaState,
};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClipboardEntry, ClipboardItem, Context, DragMoveEvent, Entity, ExternalPaths,
    Focusable, FontWeight, HighlightStyle, ObjectFit, PlatformInput, SharedString, StyledText,
    UniformListScrollHandle, Window, div, img, uniform_list,
};

use super::entries::text;
use super::reach::Reach as _;
use super::{Shell, icon};
use crate::desk::{Action, Desk, Do, Put};
use crate::look::{Look, MONO, px};

/// Rows of the card, how high each is, and how many characters it holds, in the pane beside the
/// conversation too.
const ROWS: usize = 12;
const ROW: f32 = 19.;
const WIDE: usize = 88;
const NARROW: usize = 44;
/// Most lines that show in the conversation, and most characters.
const MOST: usize = 400;
const MOST_CHARS: usize = 40_000;

/// The rows of the text that is open.
#[derive(Default)]
pub(super) struct Peek {
    word: String,
    wide: usize,
    rows: Rc<Vec<Range<usize>>>,
    colors: Rc<Painted>,
    list: UniformListScrollHandle,
}

/// Where the rows of at most `wide` characters are.
fn rows(text: &str, wide: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    for l in text.split('\n') {
        let mut from = 0;
        while let Some((cut, _)) = l[from..].char_indices().nth(wide) {
            out.push(at + from..at + from + cut);
            from += cut;
        }
        out.push(at + from..at + l.len());
        at += l.len() + 1;
    }
    // The end of the last line begins none.
    if out.len() > 1 && text.ends_with('\n') {
        out.pop();
    }
    out
}

/// What stands for files in the message box: a pill for a picture, and of others the path.
fn words_for(c: &Chat, files: &[PathBuf]) -> String {
    let word = |f: &PathBuf| {
        let f = f.display().to_string();
        let word = c.pastes().word_of(&f).map(str::to_owned);
        word.unwrap_or_else(|| file_word(&f))
    };
    files.iter().map(|f| word(f) + " ").collect()
}

/// What a message box holds for the draft of a chat.
fn content(c: &Chat, text: &str) -> InputContent {
    let mut out = InputContent::new(text.to_owned());
    for (at, p) in c.pastes().spans(text) {
        let token = InlineToken::new(p.word.clone(), p.word.clone()).with_label(p.label());
        // One that the box refuses is a word like others, which stands for the text all the same.
        out = out.clone().with_token(at, token).unwrap_or(out);
    }
    out
}

/// What a message box says while it is empty; `usual` is for messages.
pub(super) fn hint_of(c: &Chat, usual: &str) -> String {
    let shell = c.shell().map(|s| s.hint().to_owned());
    let hint = shell.or_else(|| c.box_is_for());
    hint.unwrap_or_else(|| usual.to_owned())
}

/// The pill itself.
fn pill(l: &Look, name: String) -> gpui::Div {
    div()
        .h(px(20.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .rounded_full()
        .bg(l.accent.opacity(0.1))
        .text_size(px(12.))
        .line_height(px(20.))
        .text_color(l.accent)
        .whitespace_nowrap()
        .child(icon("file", 12.).text_color(l.accent))
        .child(name)
}

/// The chat of a message box: the one of the session in view, or the one beside it.
fn chat(d: &Desk, beside: bool) -> Option<&Chat> {
    let t = d.in_view();
    if beside {
        t.beside.as_ref().map(|b| &b.chat)
    } else {
        Some(&t.chat)
    }
}

impl Shell {
    fn box_of(&self, beside: bool) -> &Entity<TextareaState> {
        if beside { &self.words } else { &self.message }
    }

    /// Which of the message boxes has the keys, if one has.
    fn writes_in(&self, window: &Window, cx: &Context<Self>) -> Option<bool> {
        [false, true].into_iter().find(|b| {
            let f = self.box_of(*b).read(cx).focus_handle(cx);
            f.is_focused(window)
        })
    }

    fn act_in(&mut self, beside: bool, it: Do, window: &mut Window, cx: &mut Context<Self>) {
        let a = if beside {
            Action::DoBeside(it)
        } else {
            Action::Do(it)
        };
        self.send(a, window, cx);
    }

    /// What a message box stands in, which takes a paste and a copy before the box does. The window
    /// as a whole doesn't, since it goes by who takes them whether text or a box has the keys.
    pub(super) fn takes_pastes<E: InteractiveElement>(e: E, cx: &Context<Self>) -> E {
        e.capture_action(cx.listener(Self::on_paste))
            .capture_action(cx.listener(|this, _: &Copy, window, cx| this.after_copy(window, cx)))
            .capture_action(cx.listener(|this, _: &Cut, window, cx| this.after_copy(window, cx)))
            .capture_action(cx.listener(|this, _: &Backspace, window, cx| {
                this.leave_mode(window, cx);
            }))
            .capture_action(
                cx.listener(|this, _: &DeleteToPreviousWordStart, window, cx| {
                    this.leave_mode(window, cx);
                }),
            )
            .capture_action(
                cx.listener(|this, _: &DeleteToBeginningOfLine, window, cx| {
                    this.leave_mode(window, cx);
                }),
            )
    }

    /// Tells the chat of a message box what is in there now.
    pub(super) fn box_changed(
        &mut self,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let marks = self.marks_of[usize::from(beside)].clone();
        self.box_holds(beside, &marks, window, cx);
        self.mind_pills(beside, cx);
    }

    /// The same, with `marks` in front of it. One that was just typed there goes over into the mode.
    fn box_holds(
        &mut self,
        beside: bool,
        marks: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = self.box_of(beside).clone();
        let (text, caret) = (m.read(cx).value().to_string(), m.read(cx).cursor());
        let whole = format!("{marks}{text}");
        let typed = Do::Typed {
            text: whole.clone(),
            caret: marks.len() + caret,
        };
        self.act_in(beside, typed, window, cx);
        self.store.clone().with_state(|d| {
            // Where the chat holds something else, the box is filled with that.
            let Some(c) = chat(d, beside).filter(|c| c.draft() == whole) else {
                return;
            };
            let begins = c.shell().map_or(0, |s| s.begins).max(marks.len());
            whole[..begins].clone_into(&mut self.marks_of[usize::from(beside)]);
            let new = begins - marks.len();
            if new > 0 {
                m.update(cx, |m, cx| {
                    m.set_value(content(c, &text[new..]), window, cx);
                    let at = caret.saturating_sub(new);
                    m.set_selected_range(at..at, cx);
                });
            }
        });
    }

    /// Backspace with nothing before the caret takes a `!` away, and so leaves the mode.
    fn leave_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(beside) = self.writes_in(window, cx) else {
            return;
        };
        let m = self.box_of(beside).read(cx);
        let mut marks = self.marks_of[usize::from(beside)].clone();
        if m.cursor() == 0 && m.selected_range().is_empty() && marks.pop().is_some() {
            cx.stop_propagation();
            self.box_holds(beside, &marks, window, cx);
        }
    }

    /// A message box, in which a pill stands for each long text that was pasted.
    pub(super) fn writing(&self, beside: bool, cx: &Context<Self>) -> Textarea {
        let l = self.look;
        let shell = cx.entity().downgrade();
        Textarea::new(self.box_of(beside))
            .token(move |t, _, _| {
                let name = t.token().label().to_string();
                div().px(px(1.)).child(
                    pill(&l, name)
                        .cursor_pointer()
                        .when(t.is_selected(), |e| e.bg(l.accent.opacity(0.3)))
                        .hover(move |s| s.bg(l.accent.opacity(0.17))),
                )
            })
            .on_token_click(move |e, window, cx| {
                let (word, end) = (e.token().id().to_string(), e.range().end);
                let _ = shell.update(cx, |this, cx| {
                    let at = this.marks_of[usize::from(beside)].len() + end;
                    this.act_in(beside, Do::OpenPaste { word, at }, window, cx);
                });
            })
    }

    /// Fills a message box with the draft of its chat.
    pub(super) fn fill_box(
        &mut self,
        beside: bool,
        c: &Chat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let begins = c.shell().map_or(0, |s| s.begins);
        let (marks, text) = c.draft().split_at(begins);
        marks.clone_into(&mut self.marks_of[usize::from(beside)]);
        let content = content(c, text);
        self.box_of(beside).update(cx, |m, cx| {
            let end = content.text().len();
            m.set_value(content, window, cx);
            m.set_selected_range(end..end, cx);
        });
    }

    /// Replaces a part of a message box, which its user can take back.
    pub(super) fn put_in_box(
        &self,
        beside: bool,
        put: &Put,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let begins = self.marks_of[usize::from(beside)].len();
        let at = put.at.start.saturating_sub(begins)..put.at.end.saturating_sub(begins);
        self.box_of(beside).update(cx, |m, cx| {
            m.set_selected_range(at, cx);
            m.replace(put.text.clone(), window, cx);
        });
        // A button had the keys.
        let keys = self.box_of(beside).read(cx).focus_handle(cx);
        keys.focus(window, cx);
    }

    /// Makes pills of the words that stand for a text, wherever they came from: a paste, or a copy
    /// of a pill.
    pub(super) fn mind_pills(&self, beside: bool, cx: &mut Context<Self>) {
        let m = self.box_of(beside).clone();
        self.store.with_state(|d| {
            let Some(c) = chat(d, beside).filter(|c| !c.pastes().is_empty()) else {
                return;
            };
            m.update(cx, |m, cx| {
                let content = content(c, &m.value());
                // It says no while a letter is put together, and is asked again after that.
                let _ = m.set_tokens(content, cx);
            });
        });
    }

    /// Takes a long text from the clipboard, before the box does.
    pub(super) fn on_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(beside) = self.writes_in(window, cx) else {
            return;
        };
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if let Some(files) = self.files_in(&item, window, cx) {
            cx.stop_propagation();
            return self.put_files(beside, files, window, cx);
        }
        let Some(text) = item.text() else {
            return;
        };
        let text: Arc<str> = text.replace("\r\n", "\n").replace('\r', "\n").into();
        let long = |d: &Desk| chat(d, beside).is_some_and(|c| c.is_long_paste(&text));
        if !self.store.with_state(long) {
            return;
        }
        cx.stop_propagation();
        self.act_in(beside, Do::Pasted(text.clone()), window, cx);
        let word = self.store.with_state(|d| {
            let c = chat(d, beside)?;
            c.pastes().word_of(&text).map(str::to_owned)
        });
        if let Some(word) = word {
            let m = self.box_of(beside).clone();
            m.update(cx, |m, cx| m.replace(word, window, cx));
        }
    }

    /// The files that were copied, or one with the picture that was, if that is what the clipboard
    /// has. None of them where that can't be kept, which it says.
    fn files_in(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Vec<PathBuf>> {
        let mut picture = None;
        for e in item.entries() {
            match e {
                ClipboardEntry::ExternalPaths(files) => return Some(files.paths().to_vec()),
                ClipboardEntry::String(_) => return None,
                ClipboardEntry::Image(i) => picture = picture.or(Some(i)),
            }
        }
        let i = picture?;
        Some(match self.desktop.picture(&i.bytes, i.format.extension()) {
            Ok(file) => vec![file],
            Err(e) => {
                self.send(
                    Action::Say(format!("The picture can't be kept: {e}.")),
                    window,
                    cx,
                );
                Vec::new()
            }
        })
    }

    /// Files are carried over the window. After a key nothing in it takes a drop before the mouse
    /// moved, and the program that they come from has the mouse. So it is told of the move.
    pub(super) fn on_files_over(
        e: &DragMoveEvent<ExternalPaths>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if window.last_input_was_keyboard() {
            let moved = PlatformInput::MouseMove(e.event.clone());
            window.defer(cx, move |window, cx| {
                window.dispatch_event(moved, cx);
            });
        }
    }

    /// Files were let go over the conversation.
    pub(super) fn on_files(
        &mut self,
        files: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let beside = self.writes_in(window, cx) == Some(true);
        if beside || !self.hidden {
            self.put_files(beside, files.paths().to_vec(), window, cx);
        }
    }

    fn put_files(
        &mut self,
        beside: bool,
        files: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.act_in(beside, Do::Files(files.clone()), window, cx);
        let words = |d: &Desk| chat(d, beside).map(|c| words_for(c, &files));
        let words = self.store.with_state(words).unwrap_or_default();
        let m = self.box_of(beside).clone();
        m.read(cx).focus_handle(cx).focus(window, cx);
        m.update(cx, |m, cx| m.replace(words, window, cx));
    }

    /// What was copied out of a message box has the texts and not their words.
    pub(super) fn after_copy(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(beside) = self.writes_in(window, cx) else {
            return;
        };
        let store = self.store.clone();
        window.defer(cx, move |_, cx| {
            let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
                return;
            };
            let whole = store.with_state(|d| {
                let pastes = chat(d, beside)?.pastes();
                (!pastes.spans(&text).is_empty()).then(|| pastes.plain(&text))
            });
            if let Some(whole) = whole {
                cx.write_to_clipboard(ClipboardItem::new_string(whole));
            }
        });
    }

    /// Opens the pasted text that the caret is beside. `false` where there is none, or it is open.
    pub(super) fn open_paste_here(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(beside) = self.writes_in(window, cx) else {
            return false;
        };
        let m = self.box_of(beside).read(cx);
        let (text, caret) = (m.value(), m.cursor());
        let found = self.store.with_state(|d| {
            let c = chat(d, beside).filter(|c| c.opened_paste().is_none())?;
            let (at, p) = c.pastes().at(&text, caret)?;
            let word = p.word.clone();
            let at = self.marks_of[usize::from(beside)].len() + at.end;
            Some(Do::OpenPaste { word, at })
        });
        let Some(it) = found else { return false };
        self.act_in(beside, it, window, cx);
        true
    }

    /// The pasted text that is open, over the message box that it is in.
    pub(super) fn paste_card(
        &mut self,
        c: &Chat,
        beside: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        let p = c.opened_paste()?;
        let wide = if beside { NARROW } else { WIDE };
        let peek = &mut self.peeks[usize::from(beside)];
        if peek.word != p.word || peek.wide != wide {
            *peek = Peek {
                word: p.word.clone(),
                wide,
                rows: Rc::new(rows(&p.text, wide)),
                colors: Rc::new(Painted::new(guess(&p.text), &p.text)),
                list: UniformListScrollHandle::new(),
            };
        }
        let (at, all, colors) = (peek.rows.clone(), p.text.clone(), peek.colors.clone());
        let n = at.len();
        let body = uniform_list("pasted", n, move |range, _, _| {
            range
                .map(|i| {
                    let mut row = String::new();
                    let mut looks = Vec::new();
                    for (token, r) in colors.within(at[i].clone()) {
                        let from = row.len();
                        row.push_str(&clean(&all[r]));
                        let color = l.of_token(token);
                        looks.extend(color.map(|c| (from..row.len(), HighlightStyle::color(c))));
                    }
                    div()
                        .h(px(ROW))
                        .whitespace_nowrap()
                        .child(StyledText::new(SharedString::from(row)).with_highlights(looks))
                })
                .collect()
        })
        .track_scroll(&peek.list)
        // Half a row says that there is more.
        .h(px(ROW
            * if n > ROWS {
                ROWS as f32 + 0.5
            } else {
                n as f32
            }))
        .mx_3()
        .overflow_hidden()
        .font_family(MONO)
        .text_size(px(12.5))
        .line_height(px(ROW))
        .text_color(l.quiet);
        let picture = p.is_picture();
        let body = if picture {
            let file: Arc<Path> = Path::new(&*p.text).into();
            // One that isn't there any more shows its path all the same.
            img(file)
                .mx_3()
                .max_h(px(ROW * ROWS as f32))
                .max_w_full()
                .object_fit(ObjectFit::ScaleDown)
                .into_any_element()
        } else {
            body.into_any_element()
        };
        let does = |it: Do| {
            self.sends(
                move || {
                    if beside {
                        Action::DoBeside(it.clone())
                    } else {
                        Action::Do(it.clone())
                    }
                },
                cx,
            )
        };
        let button = |id: &'static str, name: &'static str, it: Do| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .border_1()
                .border_color(l.line)
                .text_size(px(12.5))
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .on_click(does(it))
                .reach(&l)
                .child(name)
        };
        let card = self
            .card()
            .py_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .child(div().font_weight(FontWeight::MEDIUM).child(p.label()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(l.faint)
                            .child(if picture {
                                p.text.to_string()
                            } else if p.text.chars().nth(LONG_PASTE).is_some() {
                                "The model gets its beginning, and reads the rest as it needs it"
                                    .to_owned()
                            } else {
                                "The model gets all of it".to_owned()
                            }),
                    )
                    .child(
                        div()
                            .id("close-paste")
                            .p_1()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(l.hover))
                            .on_click(does(Do::ClosePaste))
                            .reach(&l)
                            .child(icon("x", 14.).text_color(l.faint)),
                    ),
            )
            .child(body)
            .child(
                div()
                    .px_3()
                    .flex()
                    .gap_2()
                    .child(button(
                        "put-paste",
                        if picture {
                            "Write its path"
                        } else {
                            "Put it in the message"
                        },
                        Do::PutPaste { whole: true },
                    ))
                    .child(button(
                        "drop-paste",
                        "Remove",
                        Do::PutPaste { whole: false },
                    )),
            );
        Some(card.into_any_element())
    }

    /// What the user said, with a pill for each text that was pasted, or with `open` that text.
    pub(super) fn said(&self, e: &Entry, open: bool, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let key = e.key;
        let mut out: Vec<AnyElement> = Vec::new();
        // What stands on the line that is being put together.
        let mut line: Vec<AnyElement> = Vec::new();
        let ends = |line: &mut Vec<AnyElement>, out: &mut Vec<AnyElement>| {
            if !line.is_empty() {
                let row = div().flex().flex_wrap().items_center().gap_x(px(5.));
                out.push(row.children(std::mem::take(line)).into_any_element());
            }
        };
        let mut n = 0;
        for (t, name) in e.said() {
            n += 1;
            match name {
                None => {
                    let t = clean(&without_paths(t)).into_owned();
                    // The end of its first line goes with the pill before it, and its last line with
                    // the one behind.
                    let (first, rest) =
                        t.split_once('\n').map_or((&*t, None), |x| (x.0, Some(x.1)));
                    if !first.trim().is_empty() {
                        let first = first.trim_matches(' ').to_owned();
                        line.push(text(&self.marks, first, l.text).into_any_element());
                    }
                    let Some(rest) = rest else { continue };
                    ends(&mut line, &mut out);
                    let (middle, last) = rest.rsplit_once('\n').unwrap_or(("", rest));
                    n += 1;
                    if !middle.is_empty() {
                        out.push(text(&self.marks, middle.to_owned(), l.text).into_any_element());
                    }
                    n += 1;
                    if !last.trim().is_empty() {
                        let last = last.trim_matches(' ').to_owned();
                        line.push(text(&self.marks, last, l.text).into_any_element());
                    }
                }
                Some(name) => {
                    let one = div().id(("said-pill", key * 1000 + n));
                    // The first of them has the keys.
                    let one = if n <= 3 { self.as_block(one) } else { one };
                    line.push(
                        one.rounded_full()
                            .cursor_pointer()
                            .on_click(self.folds(key, cx))
                            .child(
                                pill(&l, name.to_owned())
                                    .hover(move |s| s.bg(l.accent.opacity(0.17))),
                            )
                            .into_any_element(),
                    );
                    if open {
                        ends(&mut line, &mut out);
                        let t = self.pasted_text(key * 1000 + n, t);
                        out.push(self.closes((key, n), t, cx));
                    }
                }
            }
        }
        ends(&mut line, &mut out);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(out)
            .into_any_element()
    }

    fn pasted_text(&self, id: u64, t: &str) -> AnyElement {
        let l = self.look;
        let t = t.trim_end_matches('\n');
        let some = t.match_indices('\n').nth(MOST - 1);
        let some = some.map_or(t, |(at, _)| &t[..at]);
        let some = &some[..some.floor_char_boundary(MOST_CHARS)];
        let more = (some.len() < t.len()).then(|| {
            let more = plural(lines_of(&t[some.len()..]), "line");
            div()
                .text_size(px(12.))
                .text_color(l.faint)
                .child(format!("… {more} more"))
        });
        div()
            .my_1()
            .pl(px(12.))
            .border_l_2()
            .border_color(l.accent.opacity(0.25))
            .child(self.in_colors((id, 2), guess(some), clean(some).into_owned()))
            .children(more)
            .into_any_element()
    }
}
