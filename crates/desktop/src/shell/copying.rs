//! Marks text of the conversations and of what else can only be read, and copies it.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use gpui::base::input::{Copy, SelectAll};
use gpui::base::text::TextViewState;
use gpui::prelude::*;
use gpui::{App, ClipboardItem, Context, Window};

use super::Shell;
use super::breaks::kept;
use crate::editor::Doc;
use crate::marks::{Area, AreaId, Hand, Row, Said, Scroll, Took, page_text};

/// How often an area scrolls while the mouse is held at its edge.
const STEP: std::time::Duration = std::time::Duration::from_millis(16);

/// The area of a conversation.
pub(super) const fn talk_area(id: u64) -> AreaId {
    ("talk", id)
}

/// The area of a file's lines.
pub(super) fn code_area(doc: &Doc) -> AreaId {
    let mut h = DefaultHasher::new();
    doc.path.hash(&mut h);
    ("code", h.finish())
}

pub(super) const fn code_row(at: usize) -> Row {
    Row {
        at,
        key: at as u64,
        part: 0,
    }
}

/// Markdown as it reads, without the signs that format it.
pub(super) fn plain(t: &str, cx: &mut App) -> Said {
    let kept = kept(t);
    let page = cx.new(|cx| TextViewState::markdown(&kept, cx));
    let whole = page.read(cx).rendered_text().source() == kept;
    // A very long one would be ready later. Its signs do no harm.
    if whole {
        page_text(&page, cx)
    } else {
        Said::of(t)
    }
}

impl Shell {
    /// Has the mouse mark the texts in `child`.
    pub(super) fn markable(
        &self,
        id: AreaId,
        scroll: Scroll,
        child: impl IntoElement,
        cx: &Context<Self>,
    ) -> Area {
        let me = cx.entity().downgrade();
        let tell = move |hand: Hand, window: &mut Window, cx: &mut App| {
            let _ = me.update(cx, |this, cx| this.hand(hand, window, cx));
        };
        Area::new(id, &self.marks, scroll, tell, child)
    }

    fn hand(&mut self, hand: Hand, window: &mut Window, cx: &mut Context<Self>) {
        match hand {
            Hand::Pressed => {
                // Command-A means this now, and what is typed still goes to the message box.
                self.focus.focus(window, cx);
                window.prevent_default();
                cx.notify();
            }
            Hand::Moved(Took::Nothing) => {}
            Hand::Moved(Took::Edge) => {
                cx.notify();
                self.keep_scrolling(window, cx);
            }
            Hand::Moved(Took::Marked) | Hand::Up(_) | Hand::Cleared => cx.notify(),
        }
    }

    /// Scrolls for as long as the mouse is held where that happens.
    fn keep_scrolling(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.scrolls, true) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let goes_on = this.update(cx, |this, cx| {
                    this.scrolls = this.marks.scroll(cx);
                    cx.notify();
                    this.scrolls
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
                cx.background_executor().timer(STEP).await;
            }
        })
        .detach();
    }

    /// Whether the keys are in text that takes care of what is marked itself, such as a box.
    pub(super) fn in_text(window: &Window) -> bool {
        let all = window.context_stack();
        all.iter()
            .any(|c| c.contains("Input") || c.contains("TextView"))
    }

    /// Whether text is marked that no box holds, and has the keys.
    pub(super) fn has_marked(&self, window: &Window) -> bool {
        if self.focus.is_focused(window) {
            return self.marks.area().is_some();
        }
        window
            .context_stack()
            .iter()
            .any(|c| c.contains("TextView"))
    }

    /// Marks all of the conversation that was pressed last, or of the one in view.
    pub(super) fn on_mark_all(
        &mut self,
        _: &SelectAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.terminal.focus.is_focused(window) {
            return self.mark_terminal(cx);
        }
        if let Some(piece) = self.review_piece() {
            piece.update(cx, |p, cx| p.select_all(window, cx));
            return;
        }
        let (front, beside, read) = self.store.with_state(|d| {
            let t = d.in_view();
            let page = d.page.is_some() || d.archive.is_some() || d.settings.is_some();
            (t.id, t.beside.as_ref().map(|b| b.id), !page)
        });
        let last = self.marks.last_area().filter(|a| self.marks.is_drawn(*a));
        let talk = [beside.filter(|b| last == Some(talk_area(*b))), Some(front)];
        let talk = talk.into_iter().flatten().next().filter(|_| read);
        match (last, talk) {
            (Some(id), _) if id.0 == "code" => {
                let len = self.store.with_state(|d| d.pair.doc().map_or(0, Doc::len));
                self.marks
                    .all(id, code_row(0), code_row(len.saturating_sub(1)));
            }
            (Some(id), _) if id.0 != "talk" => self.marks.all_drawn(id),
            (_, Some(talk)) => {
                let ends = self.panes.get(&talk).and_then(|p| {
                    let last = p.len().checked_sub(1)?;
                    Some((p.row(0)?, p.row(last)?))
                });
                if let Some((first, last)) = ends {
                    self.marks.all(talk_area(talk), first, last);
                }
            }
            _ => return cx.propagate(),
        }
        cx.notify();
    }

    pub(super) fn on_copy(&mut self, _: &Copy, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal.focus.is_focused(window) {
            // Elsewhere it is the key that stops a program.
            return if cfg!(target_os = "macos") {
                self.copy_marked(cx)
            } else {
                cx.propagate()
            };
        }
        let review = self.review_piece().filter(|p| p.read(cx).all_selected());
        let text = match review {
            Some(p) => p.update(cx, |p, cx| p.all_text(cx)),
            None => self.marked(window, cx),
        };
        if text.is_empty() {
            return cx.propagate();
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// What is marked, also where it is out of view.
    fn marked(&mut self, window: &mut Window, cx: &mut Context<Self>) -> String {
        let (Some(area), Some(rows)) = (self.marks.area(), self.marks.rows()) else {
            return String::new();
        };
        if area.0 == "code" {
            return self.code_marked(area, rows);
        }
        if area.0 != "talk" {
            return self.marks.drawn_text(cx);
        }
        let (front, beside) = self.store.with_state(|d| {
            let t = d.in_view();
            (t.id, t.beside.as_ref().map(|b| b.id))
        });
        let at_beside = beside == Some(area.1);
        if !at_beside && front != area.1 {
            // It isn't in view anymore.
            return String::new();
        }
        let marks = self.marks.clone();
        let mut out = String::new();
        let mut before = None;
        for at in rows {
            let t = marks.ask(at, || {
                if at_beside {
                    drop(self.entry_beside(at, window, cx));
                } else {
                    drop(self.entry(at, window, cx));
                }
            });
            if t.is_empty() {
                continue;
            }
            if let Some(before) = before.replace(at) {
                out.push_str(self.between(area, before, at));
            }
            out.push_str(&t);
        }
        out
    }

    /// The lines of a file, also the empty ones.
    fn code_marked(&self, area: AreaId, rows: std::ops::Range<usize>) -> String {
        let marks = self.marks.clone();
        self.store.with_state(|d| {
            let doc = d.pair.doc().filter(|doc| code_area(doc) == area);
            let lines = rows.map_while(|at| {
                let row = doc?.row(at)?;
                marks.row(area, code_row(at));
                Some(marks.ask(at, || marks.says(Said::of(row.text))))
            });
            lines.collect::<Vec<_>>().join("\n")
        })
    }

    /// What stands between two rows.
    fn between(&self, area: AreaId, a: usize, b: usize) -> &'static str {
        let Some(pane) = self.panes.get(&area.1) else {
            return "\n";
        };
        let (Some(a), Some(row), Some(b)) = (pane.item(a), pane.row(b), pane.item(b)) else {
            return "\n";
        };
        if a.0 == b.0 {
            return pane.part(row.key, b.1).map_or("\n\n", |p| p.0.after);
        }
        let close = self.store.with_state(|d| {
            let t = d.in_view();
            let c = match &t.beside {
                Some(b) if b.id == area.1 => &b.chat,
                _ => &t.chat,
            };
            let calls = |at: usize| c.entries.get(at).is_some_and(|e| e.call().is_some());
            // Lines of the same list, such as commands.
            calls(a.0) && calls(b.0)
        });
        if close { "\n" } else { "\n\n" }
    }
}
