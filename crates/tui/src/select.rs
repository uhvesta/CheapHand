//! The mouse, selecting and copying. The terminal hands every mouse event to the program, so the
//! screen selects text itself. A selection is kept in lines of the whole transcript, not of the
//! window, and can be longer than what is in view.

use std::ops::Range;

use cheaphand_view::Chat;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

use crate::line::{Join, width_of};
use crate::screen::Screen;

/// How long the pointer stays at an edge between two steps of scrolling, in milliseconds.
const CREEP: u64 = 60;

/// A place in the transcript: the line from its start, and the column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Point {
    pub line: usize,
    pub col: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct Selection {
    from: Point,
    to: Point,
    /// The button is still down.
    held: bool,
    /// Where the pointer is now, for scrolling at the edges.
    row: usize,
    col: usize,
}

impl Selection {
    /// The columns `from` to `to` of a line.
    pub fn over(line: usize, from: usize, to: usize) -> Self {
        Self {
            from: Point { line, col: from },
            to: Point {
                line,
                col: to.saturating_sub(1),
            },
            held: false,
            row: 0,
            col: 0,
        }
    }

    fn ends(&self) -> (Point, Point) {
        (self.from.min(self.to), self.from.max(self.to))
    }

    /// The columns of line `n` that are selected. The cell under the pointer is one of them.
    pub fn span(&self, n: usize) -> Option<(usize, usize)> {
        let (a, b) = self.ends();
        if (self.held && a == b) || n < a.line || n > b.line {
            return None;
        }
        let from = if n == a.line { a.col } else { 0 };
        let to = if n == b.line { b.col + 1 } else { usize::MAX };
        Some((from, to))
    }
}

/// Something in the window that can be clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Choice(usize),
    Answer(usize),
    Down,
}

#[derive(Debug, Clone)]
pub(crate) struct Hit {
    pub row: usize,
    cols: Range<usize>,
    pub what: Target,
}

impl Hit {
    pub fn new(row: usize, cols: Range<usize>, what: Target) -> Self {
        Self { row, cols, what }
    }
}

/// A press that may become a click: on what, and which question was asked then.
pub(crate) struct Press {
    what: Option<Target>,
    question: String,
}

fn asked(c: &Chat) -> String {
    c.questions
        .first()
        .map(|q| q.id.clone())
        .unwrap_or_default()
}

/// What was copied, in words.
fn amount(text: &str) -> String {
    match text.matches('\n').count() + 1 {
        1 => cheaphand_text::plural(width_of(text), "character"),
        n => format!("{n} lines"),
    }
}

impl Screen {
    pub fn mouse(&mut self, m: MouseEvent) {
        let (col, row) = (m.column as usize, m.row as usize);
        match m.kind {
            MouseEventKind::ScrollUp => self.scroll(3, true),
            MouseEventKind::ScrollDown => self.scroll(3, false),
            MouseEventKind::Down(MouseButton::Left) => self.press(col, row),
            MouseEventKind::Drag(MouseButton::Left) => self.drag(col, row),
            MouseEventKind::Up(MouseButton::Left) => self.release(col, row),
            _ => {}
        }
    }

    fn target(&self, col: usize, row: usize) -> Option<Target> {
        let mut at = self.hits.iter().filter(|h| h.row == row);
        at.find(|h| h.cols.contains(&col)).map(|h| h.what)
    }

    /// The place in the transcript under a cell of the window, or the nearest one.
    fn point(&self, col: usize, row: usize) -> Point {
        let line = self.top + row.min(self.page.saturating_sub(1));
        Point {
            line: line.min(self.total.saturating_sub(1)),
            col,
        }
    }

    fn press(&mut self, col: usize, row: usize) {
        self.selection = None;
        self.pressed = Some(Press {
            what: self.target(col, row),
            question: asked(&self.chat),
        });
        let (input, first, width) = self.input;
        if row < self.page && self.total > 0 {
            let p = self.point(col, row);
            self.selection = Some(Selection {
                from: p,
                to: p,
                held: true,
                row,
                col,
            });
        } else if row >= input && self.target(col, row).is_none() && !self.editor.is_empty() {
            self.editor
                .click(row - input + first, col.saturating_sub(2), width);
            self.typed();
        }
    }

    fn drag(&mut self, col: usize, row: usize) {
        let p = self.point(col, row);
        if let Some(s) = self.selection.as_mut().filter(|s| s.held) {
            (s.to, s.row, s.col) = (p, row, col);
        }
    }

    /// While the pointer is held at an edge, goes on in that direction.
    pub fn creep(&mut self) {
        let Some(s) = self.selection.as_ref().filter(|s| s.held && s.from != s.to) else {
            return;
        };
        let back = s.row == 0 && self.top > 0;
        let on = s.row + 1 >= self.page && self.up > 0;
        if !(back || on) || self.chat.now < self.crept + CREEP {
            return;
        }
        self.crept = self.chat.now;
        let col = s.col;
        self.scroll(2, back);
        let line = if back {
            self.top.saturating_sub(2)
        } else {
            (self.top + self.page + 1).min(self.total.saturating_sub(1))
        };
        if let Some(s) = &mut self.selection {
            s.to = Point { line, col };
        }
    }

    /// Whether the window has to be drawn again soon because the pointer is at an edge.
    pub fn creeping(&self) -> bool {
        let held = self.selection.as_ref().is_some_and(|s| s.held);
        held && self.total > self.page
    }

    fn release(&mut self, col: usize, row: usize) {
        let Some(p) = self.pressed.take() else { return };
        if let Some(s) = &mut self.selection {
            s.held = false;
            if s.from != s.to {
                let text = self.selected();
                if !text.trim().is_empty() {
                    let what = amount(&text);
                    self.chat.copy(text, &what);
                }
                return;
            }
            self.selection = None;
            // A click in the transcript opens or folds what is there.
            if let Some((i, _)) = self.entry_at(self.point(col, row).line) {
                self.fold(i);
            }
            return;
        }
        // A click counts only where the button went down and up on the same thing.
        let what = p.what.filter(|w| self.target(col, row) == Some(*w));
        match what {
            Some(Target::Choice(i)) => {
                if let Some(m) = &mut self.chat.menu {
                    m.at = i;
                    self.chat.choose();
                }
            }
            Some(Target::Down) => self.up = 0,
            Some(Target::Answer(i))
                if p.question == asked(&self.chat) && self.editor.is_empty() =>
            {
                self.chat.answer(i);
            }
            _ => {}
        }
    }

    /// The selected text, without the margin and with wrapped lines whole again.
    pub fn selected(&self) -> String {
        let Some(s) = &self.selection else {
            return String::new();
        };
        let (a, b) = s.ends();
        let mut out = String::new();
        for (i, (n, line)) in self.lines(a.line, b.line + 1).into_iter().enumerate() {
            let Some((from, to)) = s.span(n) else {
                continue;
            };
            if i > 0 {
                out.push_str(match line.map_or(Join::Not, |l| l.join) {
                    Join::Not => "\n",
                    Join::Tight => "",
                    Join::Spaced => " ",
                });
            }
            if let Some(l) = line {
                let [_, part, _] = l.cut(from.max(l.margin), to);
                out.push_str(part.text().trim_end());
            }
        }
        out
    }

    /// Ctrl-Y: the selection, else the entry Tab is on, else the last answer.
    pub fn copy_best(&mut self) {
        let text = self.selected();
        if !text.is_empty() {
            let what = amount(&text);
            return self.chat.copy(text, &what);
        }
        match self.cursor.and_then(|i| self.chat.entries.get(i)) {
            Some(e) => {
                let (text, what) = e.source();
                self.chat.copy(text, what);
            }
            None => self.chat.copy_named(""),
        }
    }
}
