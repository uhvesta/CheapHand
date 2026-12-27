//! The mouse, selecting and copying. The terminal hands every mouse event to the program, so the
//! screen selects text itself. A selection is kept in lines of the whole transcript, not of the
//! window, and can be longer than what is in view.

pub(crate) mod low;

use std::ops::Range;

use cheaphand_view::{Chat, Which};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use unicode_segmentation::UnicodeSegmentation;

use crate::line::{Join, Line, width_of};
use crate::screen::Screen;

/// How long the pointer stays at an edge between two steps of scrolling, in milliseconds.
const CREEP: u64 = 60;

/// A place in the transcript: the line from its start, and the column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Point {
    pub line: usize,
    pub col: usize,
}

/// An entry that a click inside it folded, and the first line that was in view then. If a second
/// click follows, which picks a word there, it is opened again.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Folded {
    entry: u64,
    top: usize,
}

/// What a selection grows by: a second press takes a word, and a third a line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Unit {
    #[default]
    Cell,
    Word,
    Line,
}

/// How soon after another a press belongs to it, in milliseconds.
const AGAIN: u64 = 400;

/// The last press, for telling a second one on the same place from another.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tap {
    at: u64,
    cell: (usize, usize),
    unit: Unit,
}

#[derive(Debug, Clone)]
pub(crate) struct Selection {
    from: Point,
    to: Point,
    /// What the first press took, which stays selected wherever the pointer goes.
    first: (Point, Point),
    unit: Unit,
    /// The button is still down, and the pointer has moved since.
    held: bool,
    moved: bool,
    /// The window followed what is written when the button went down.
    follows: bool,
    /// Where the pointer is now, for scrolling at the edges.
    row: usize,
    col: usize,
}

impl Selection {
    /// The columns `from` to `to` of a line.
    pub fn over(line: usize, from: usize, to: usize) -> Self {
        let from = Point { line, col: from };
        let col = to.saturating_sub(1);
        Self {
            from,
            to: Point { line, col },
            first: (from, from),
            unit: Unit::Word,
            held: false,
            moved: false,
            follows: false,
            row: 0,
            col: 0,
        }
    }

    fn ends(&self) -> (Point, Point) {
        (self.from.min(self.to), self.from.max(self.to))
    }

    /// Goes from what was pressed first to what lies from `a` to `b`.
    fn reach(&mut self, (a, b): (Point, Point)) {
        (self.from, self.to) = if a < self.first.0 {
            (self.first.1, a)
        } else {
            (self.first.0, b.max(self.first.1))
        };
    }

    /// Whether anything is selected, and not only a place pressed.
    fn is_some(&self) -> bool {
        self.unit != Unit::Cell || self.from != self.to
    }

    /// The columns of line `n` that are selected. The cell under the pointer is one of them.
    pub fn span(&self, n: usize) -> Option<(usize, usize)> {
        let (a, b) = self.ends();
        if !self.is_some() || n < a.line || n > b.line {
            return None;
        }
        let from = if n == a.line { a.col } else { 0 };
        let to = if n == b.line {
            b.col.saturating_add(1)
        } else {
            usize::MAX
        };
        Some((from, to))
    }

    /// The button is down on the transcript, which then has to hold still.
    pub fn holds(&self) -> bool {
        self.held
    }

    /// The lines it is kept in, to move them with the text.
    pub fn lines(&mut self) -> [&mut usize; 4] {
        [
            &mut self.from.line,
            &mut self.to.line,
            &mut self.first.0.line,
            &mut self.first.1.line,
        ]
    }
}

/// Something in the window that can be clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// Something that waits, which a click takes back.
    Waits(Which),
    Choice(usize),
    /// What can be set on the chosen line of a list.
    Level(usize),
    Size(usize),
    /// Where the sessions of a table are from.
    Source(usize),
    Answer(usize),
    /// One of several questions that are asked at once.
    Page(usize),
    Down,
    /// The first line of an opened entry, which stays at the top while the rest is scrolled.
    Head(usize),
    /// What is done with the pasted text that is open.
    PutIn,
    TakeOut,
    Close,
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

    /// The same so many rows further down and columns to the right.
    pub fn moved(self, rows: usize, cols: usize) -> Self {
        let cols = self.cols.start + cols..self.cols.end + cols;
        Self::new(self.row + rows, cols, self.what)
    }
}

/// A press that may become a click: on what, and which question was asked then.
pub(crate) struct Press {
    what: Option<Target>,
    cell: (usize, usize),
    /// It took a selection away, which is all that this click does.
    clears: bool,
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

/// The columns of the first and the last cell of the word at `col`. What belongs to a path, an
/// address or a name in code is one word.
fn word_at(l: &Line, col: usize) -> Option<(usize, usize)> {
    let kind = |g: &str| {
        let c = g.chars().next().unwrap_or(' ');
        if c.is_alphanumeric() || "_-./~+@%:=?&#$".contains(c) {
            0
        } else if c.is_whitespace() {
            1
        } else {
            2
        }
    };
    let mut cells = Vec::new();
    let mut at = 0;
    for g in l.spans.iter().flat_map(|s| s.text.graphemes(true)) {
        let w = width_of(g);
        cells.push((at, at + w.max(1) - 1, kind(g), g));
        at += w;
    }
    let on = cells.iter().position(|c| (c.0..=c.1).contains(&col))?;
    if cells[on].0 < l.margin {
        return None;
    }
    let same = |i: &usize| cells[*i].2 == cells[on].2 && cells[*i].0 >= l.margin;
    let mut a = (0..=on).rev().take_while(same).last()?;
    let mut b = (on..cells.len()).take_while(same).last()?;
    // The end of a sentence isn't part of its last word.
    if cells[on].2 == 0 {
        let stop = |i: usize| matches!(cells[i].3, "." | ":" | "?" | "&" | "=");
        while b > on && stop(b) {
            b -= 1;
        }
        while a < on && matches!(cells[a].3, ":" | "=") {
            a += 1;
        }
    }
    Some((cells[a].0, cells[b].1))
}

/// The first and the last of the lines that line `n` was broken into.
fn whole_line<'a>(line: impl Fn(usize) -> Option<&'a Line>, n: usize) -> (usize, usize) {
    let goes_on = |n: usize| line(n).is_some_and(|l| l.join != Join::Not);
    let (mut a, mut b) = (n, n);
    while a > 0 && goes_on(a) {
        a -= 1;
    }
    while goes_on(b + 1) {
        b += 1;
    }
    (a, b)
}

/// The word or the line around a place.
fn around<'a>(
    line: impl Fn(usize) -> Option<&'a Line> + Copy,
    p: Point,
    unit: Unit,
) -> (Point, Point) {
    let at = |line, col| Point { line, col };
    match unit {
        Unit::Cell => (p, p),
        Unit::Line => {
            let (a, b) = whole_line(line, p.line);
            (at(a, 0), at(b, usize::MAX))
        }
        Unit::Word => {
            let Some((a, b)) = line(p.line).and_then(|l| word_at(l, p.col)) else {
                return (p, p);
            };
            let (mut from, mut to) = (at(p.line, a), at(p.line, b));
            // A long path may be broken in its middle.
            while let Some(l) = line(from.line).filter(|l| l.join == Join::Tight) {
                if from.col > l.margin || from.line == 0 {
                    break;
                }
                let n = from.line - 1;
                let end = line(n).map_or(0, Line::width).saturating_sub(1);
                let Some((a, _)) = line(n).and_then(|l| word_at(l, end)) else {
                    break;
                };
                from = at(n, a);
            }
            while let Some(next) = line(to.line + 1).filter(|l| l.join == Join::Tight) {
                if to.col + 1 < line(to.line).map_or(0, Line::width) {
                    break;
                }
                let Some((_, b)) = word_at(next, next.margin) else {
                    break;
                };
                to = at(to.line + 1, b);
            }
            (from, to)
        }
    }
}

/// What `s` selects of these lines.
fn text_of<'a>(
    s: &Selection,
    lines: impl IntoIterator<Item = (usize, Option<&'a Line>)>,
) -> String {
    let mut out = String::new();
    let mut first = true;
    for (n, line) in lines {
        let Some((from, to)) = s.span(n) else {
            continue;
        };
        match line.map_or(Join::Not, |l| l.join) {
            _ if std::mem::take(&mut first) => {}
            Join::Not => {
                out.truncate(out.trim_end_matches(' ').len());
                out.push('\n');
            }
            Join::Tight => {}
            Join::Spaced(n) => out.extend(std::iter::repeat_n(' ', n)),
        }
        if let Some(l) = line {
            let [_, part, _] = l.cut(from.max(l.margin), to);
            out.push_str(&part.text());
        }
    }
    out.truncate(out.trim_end().len());
    out
}

impl Screen {
    pub fn mouse(&mut self, m: MouseEvent) {
        let (col, row) = (m.column as usize, m.row as usize);
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                self.scroll(3, m.kind == MouseEventKind::ScrollUp);
                // With the button down the selection goes along.
                if let Some(s) = self.selection.as_mut().filter(|s| s.held) {
                    (s.moved, s.row, s.col) = (true, row, col);
                    s.follows = false;
                }
            }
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
        let clears = self.selection.take().is_some_and(|s| s.is_some()) | self.low.clear();
        let folded = self.folded.take().filter(|_| self.is_again(col, row));
        if let Some(f) = folded {
            self.open_again(f);
        }
        self.pressed = Some(Press {
            what: self.target(col, row).filter(|_| folded.is_none()),
            cell: (col, row),
            clears,
            question: asked(&self.chat),
        });
        let input = self.input;
        if folded.is_none() && matches!(self.target(col, row), Some(Target::Head(_))) {
            return;
        }
        if row < self.page && self.total > 0 {
            let p = self.point(col, row);
            let unit = self.unit_of_press(col, row);
            let first = self.around(p, unit);
            self.selection = Some(Selection {
                from: first.0,
                to: first.1,
                first,
                unit,
                held: true,
                moved: false,
                follows: self.up == 0,
                row,
                col,
            });
            return;
        }
        self.press_low(col, row, self.target(col, row));
        if row >= input.row
            && self.low.part_at(row) != Some(low::Part::Foot)
            && self.target(col, row).is_none()
            && !self.editor.is_empty()
        {
            let row = row - input.row + input.first;
            self.editor
                .click(row, col.saturating_sub(input.col), input.width);
            let at = self.editor.caret();
            let on = self.chat.pastes().spans(self.editor.text()).into_iter();
            let mut on = on.filter(|(r, _)| r.contains(&at));
            let on = on.next().map(|(r, p)| (r.end, p.word.clone()));
            if let Some((end, _)) = &on {
                // Two quick clicks here open and close.
                self.tapped = Tap::default();
                self.editor.go(*end);
            }
            let open = self.chat.opened_paste().map(|p| p.word.clone());
            self.typed();
            self.chat.close_paste();
            // A second click closes it.
            if let Some((end, w)) = on.filter(|(_, w)| open.as_ref() != Some(w)) {
                self.chat.open_paste(&w, end);
            }
        }
    }

    /// Whether a press here comes so soon after another that they belong together.
    fn is_again(&self, col: usize, row: usize) -> bool {
        let t = self.tapped;
        let near = t.cell.1 == row && t.cell.0.abs_diff(col) <= 1;
        t.at > 0 && self.chat.now < t.at + AGAIN && near
    }

    /// Opens what the click before this one folded, with everything where it was.
    fn open_again(&mut self, f: Folded) {
        let at = self.chat.entries.iter().position(|e| e.key == f.entry);
        let Some(at) = at.filter(|at| !self.is_open(*at)) else {
            return;
        };
        self.fold(at);
        self.up = self.total.saturating_sub(f.top + self.page);
        self.top = f.top;
    }

    /// What this press takes: a word where it is the second one on this place, then a line.
    fn unit_of_press(&mut self, col: usize, row: usize) -> Unit {
        if row < self.page
            && let Some((i, 0)) = self.entry_at(self.point(col, row).line)
            && self.chat.entries[i].folds()
        {
            // Two quick clicks here open and fold.
            self.tapped = Tap::default();
            return Unit::Cell;
        }
        let again = self.is_again(col, row);
        let unit = match self.tapped.unit {
            Unit::Cell if again => Unit::Word,
            Unit::Word if again => Unit::Line,
            _ => Unit::Cell,
        };
        self.tapped = Tap {
            at: self.chat.now.max(1),
            cell: (col, row),
            unit,
        };
        unit
    }

    pub(crate) fn line(&self, n: usize) -> Option<&Line> {
        self.lines(n, n + 1).into_iter().next().and_then(|l| l.1)
    }

    /// The word or the line around a place.
    fn around(&self, p: Point, unit: Unit) -> (Point, Point) {
        around(|n| self.line(n), p, unit)
    }

    fn drag(&mut self, col: usize, row: usize) {
        if self.drag_low(col, row) {
            return;
        }
        // Some terminals tell of the smallest move, within the same cell.
        let cell = self.pressed.as_ref().map(|p| p.cell);
        let still = self.selection.as_ref().is_some_and(|s| !s.moved);
        if still && cell == Some((col, row)) {
            return;
        }
        if let Some(s) = self.selection.as_mut().filter(|s| s.held) {
            (s.moved, s.row, s.col) = (true, row, col);
            self.stretch();
        }
    }

    /// Selects up to where the pointer is, which may be over another text than before.
    pub fn stretch(&mut self) {
        let Some(s) = self.selection.as_ref().filter(|s| s.held && s.moved) else {
            return;
        };
        let ends = self.around(self.point(s.col, s.row), s.unit);
        if let Some(s) = &mut self.selection {
            s.reach(ends);
        }
    }

    /// While the pointer is held at an edge, goes on in that direction.
    pub fn creep(&mut self) {
        let Some(s) = self.selection.as_ref().filter(|s| s.held && s.moved) else {
            return;
        };
        let row = s.row;
        let back = row == 0 && self.top > 0;
        let on = row + 1 >= self.page && self.up > 0;
        if !(back || on) || self.chat.now < self.crept + CREEP {
            return;
        }
        self.crept = self.chat.now;
        if let Some(s) = &mut self.selection {
            s.follows = false;
        }
        // Further out goes faster.
        let past = row.saturating_sub(self.page);
        self.scroll(2 + past.min(6), back);
    }

    /// Whether the window has to be drawn again soon because the pointer is at an edge.
    pub fn creeping(&self) -> bool {
        let held = self.selection.as_ref();
        held.is_some_and(|s| s.held && s.moved) && self.total > self.page
    }

    fn release(&mut self, col: usize, row: usize) {
        let Some(p) = self.pressed.take() else { return };
        if self.release_low() {
            return;
        }
        if let Some(s) = &mut self.selection {
            s.held = false;
            let (some, follows) = (s.is_some(), s.follows);
            let click = !some && !s.moved && p.cell == (col, row);
            if some {
                let text = self.selected();
                if !text.trim().is_empty() {
                    let what = amount(&text);
                    self.chat.copy(text, &what);
                }
            } else {
                self.selection = None;
            }
            let on = self.entry_at(self.point(col, row).line);
            // The window held still while the button was down, and goes along again.
            if follows {
                self.up = 0;
            }
            // A click opens what is folded, and one anywhere in it folds it again, unless it is
            // one that only takes a selection away.
            if let Some((i, n)) = on.filter(|_| click)
                && let Some(entry) = self.chat.entries.get(i).map(|e| e.key)
            {
                let inside = n > 0 && self.is_open(i);
                if inside && p.clears {
                    return;
                }
                let top = self.top;
                self.fold(i);
                self.folded = inside.then_some(Folded { entry, top });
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
            Some(Target::Level(n)) => {
                if let Some(m) = &mut self.chat.menu {
                    m.set_level(m.at, n);
                }
            }
            Some(Target::Source(n)) => {
                if let Some(m) = &mut self.chat.menu {
                    m.set_source(n);
                }
            }
            Some(Target::Size(n)) => {
                if let Some(m) = &mut self.chat.menu {
                    m.set_size(m.at, n);
                }
            }
            Some(Target::Waits(w)) => self.chat.take_away(w),
            Some(Target::Down) => self.go_to_end(),
            Some(Target::Head(i)) => self.fold(i),
            Some(Target::PutIn) => self.chat.put_in(),
            Some(Target::TakeOut) => self.chat.take_out(),
            Some(Target::Close) => {
                self.chat.close_paste();
            }
            Some(Target::Answer(i)) if p.question == asked(&self.chat) => {
                self.chat.answer(i);
            }
            Some(Target::Page(i)) if p.question == asked(&self.chat) => {
                self.chat.go_to_page(i);
            }
            _ => {}
        }
    }

    /// Whether something is selected, wherever.
    pub fn selects(&self) -> bool {
        self.selection.is_some() || self.low.is_some()
    }

    /// The selected text, without the margin and with wrapped lines whole again.
    pub fn selected(&self) -> String {
        let Some(s) = &self.selection else {
            return self.low.text();
        };
        let (a, b) = s.ends();
        text_of(s, self.lines(a.line, b.line + 1))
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
