//! Selecting in what stands under the conversation: the line with the folder and the title, what
//! waits or is offered, the message box, a question and the bottom line. These are written anew
//! while the model works, so what is selected is taken from how they were when the button went
//! down.

use super::{Point, Selection, Target, Unit, amount, around, text_of};
use crate::line::{Line, width_of};
use crate::screen::Screen;

/// The parts from the top to the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Part {
    Over,
    Above,
    Box,
    Panel,
    Foot,
}

/// A line there: which of its part, where it was drawn last, and what it said.
#[derive(Debug, Clone)]
struct Row {
    part: Part,
    n: usize,
    y: usize,
    x: usize,
    line: Line,
}

/// What is selected, in lines that count from the first of `rows`.
#[derive(Debug, Clone)]
struct Marked {
    by: Selection,
    rows: Vec<Row>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Low {
    rows: Vec<Row>,
    marked: Option<Marked>,
}

impl Low {
    /// The lines are about to be drawn anew.
    pub fn begin(&mut self) {
        self.rows.clear();
    }

    /// Takes note of a line, and gives it back as it is to be drawn.
    pub fn draws(&mut self, part: Part, n: usize, (x, y): (usize, usize), mut line: Line) -> Line {
        if part != Part::Box {
            let text = line.text();
            let blank = text.len() - text.trim_start_matches(' ').len();
            line.margin = line.margin.max(blank);
        }
        let mut out = None;
        if let Some(m) = &self.marked
            && let Some(i) = m.rows.iter().position(|r| (r.part, r.n) == (part, n))
            && let Some((from, to)) = m.by.span(i)
        {
            let was = &m.rows[i].line;
            // It holds still under the pointer.
            out = if m.by.held {
                Some(was.marked(from, to))
            } else {
                still(was, (from, to), &line).map(|(a, b)| line.marked(a, b))
            };
        }
        let given = out.unwrap_or_else(|| line.clone());
        self.rows.push(Row {
            part,
            n,
            y,
            x,
            line,
        });
        given
    }

    /// All lines are drawn. What isn't there any more isn't selected either.
    pub fn done(&mut self) {
        let gone = |m: &Marked| {
            !m.by.held
                && !m.rows.iter().enumerate().any(|(i, was)| {
                    let now = { self.rows.iter() }.find(|r| (r.part, r.n) == (was.part, was.n));
                    let span = m.by.span(i);
                    now.zip(span)
                        .is_some_and(|(now, span)| still(&was.line, span, &now.line).is_some())
                })
        };
        if self.marked.as_ref().is_some_and(gone) {
            self.marked = None;
        }
    }

    /// Whether something of this part is selected, or about to be.
    pub fn holds(&self, part: Part) -> bool {
        self.marked.as_ref().is_some_and(|m| {
            let (a, b) = m.by.ends();
            m.rows[a.line].part <= part && part <= m.rows[b.line].part
        })
    }

    pub fn is_some(&self) -> bool {
        self.marked.as_ref().is_some_and(|m| m.by.is_some())
    }

    /// Lets go of what is selected, and says whether there was something.
    pub fn clear(&mut self) -> bool {
        self.marked.take().is_some_and(|m| m.by.is_some())
    }

    pub fn part_at(&self, y: usize) -> Option<Part> {
        self.rows.iter().find(|r| r.y == y).map(|r| r.part)
    }

    pub fn text(&self) -> String {
        let Some(m) = &self.marked else {
            return String::new();
        };
        let lines = m.rows.iter().enumerate();
        text_of(&m.by, lines.map(|(i, r)| (i, Some(&r.line))))
    }

    fn press(&mut self, (col, row): (usize, usize), unit: Unit) {
        let Some(i) = self.rows.iter().position(|r| r.y == row) else {
            return;
        };
        let rows = self.rows.clone();
        let p = Point {
            line: i,
            col: col.saturating_sub(rows[i].x),
        };
        let first = around(|n| rows.get(n).map(|r| &r.line), p, unit);
        let by = Selection {
            from: first.0,
            to: first.1,
            first,
            unit,
            held: true,
            moved: false,
            follows: false,
            row,
            col,
        };
        self.marked = Some(Marked { by, rows });
    }

    /// Selects up to where the pointer is, or the nearest place that can be.
    fn drag(&mut self, col: usize, row: usize) -> bool {
        let Some(m) = self.marked.as_mut().filter(|m| m.by.held) else {
            return false;
        };
        let near = |r: &(usize, &Row)| r.1.y.abs_diff(row);
        let Some((i, r)) = m.rows.iter().enumerate().min_by_key(near) else {
            return false;
        };
        let line = i;
        let over = m.rows.first().is_some_and(|r| row < r.y);
        let col = if over { 0 } else { col.saturating_sub(r.x) };
        let unit = m.by.unit;
        let ends = around(
            |n| m.rows.get(n).map(|r| &r.line),
            Point { line, col },
            unit,
        );
        m.by.moved = true;
        m.by.reach(ends);
        true
    }
}

impl Screen {
    /// The button went down under the conversation.
    pub(super) fn press_low(&mut self, col: usize, row: usize, what: Option<Target>) {
        // A second press on what a click just did something to is another click.
        let unit = if what.is_some_and(|w| w != Target::Down) {
            self.tapped = super::Tap::default();
            Unit::Cell
        } else {
            self.unit_of_press(col, row)
        };
        self.low.press((col, row), unit);
    }

    pub(super) fn drag_low(&mut self, col: usize, row: usize) -> bool {
        let Some(m) = self.low.marked.as_ref().filter(|m| m.by.held) else {
            return false;
        };
        if !m.by.moved
            && let Some(p) = &self.pressed
        {
            // A click on something may slip a little.
            let slip = usize::from(p.what.is_some());
            if p.cell.1 == row && p.cell.0.abs_diff(col) <= slip {
                return true;
            }
        }
        self.low.drag(col, row)
    }

    /// Copies what the button was let go of over, if anything was selected there.
    pub(super) fn release_low(&mut self) -> bool {
        let Some(m) = &mut self.low.marked else {
            return false;
        };
        m.by.held = false;
        if !m.by.is_some() {
            self.low.clear();
            return false;
        }
        let text = self.low.text();
        if !text.trim().is_empty() {
            let what = amount(&text);
            self.chat.copy(text, &what);
        }
        true
    }
}

/// Where the columns `span` of `was` stand in `now`, which may count on, or be about something else.
fn still(was: &Line, span: (usize, usize), now: &Line) -> Option<(usize, usize)> {
    let from = span.0.max(was.margin);
    let [_, part, _] = was.cut(from, span.1);
    let part = pieces(&part.text());
    let all = pieces(&now.text());
    if part.is_empty() {
        return None;
    }
    let same = |w: &&[Piece]| w.iter().zip(&part).all(|(a, b)| a.0 == b.0);
    let found = all.windows(part.len()).filter(same);
    let at = found.min_by_key(|w| w[0].1.abs_diff(from))?;
    Some((at[0].1, at[at.len() - 1].2))
}

/// A character, or a whole number or time, and the columns that it begins and ends at.
type Piece = (char, usize, usize);

fn pieces(text: &str) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut col = 0;
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        let from = col;
        col += width_of(c.encode_utf8(&mut [0; 4]));
        let mut is = c;
        if c.is_ascii_digit() {
            is = '0';
            loop {
                while rest.next_if(char::is_ascii_digit).is_some() {
                    col += 1;
                }
                // A time goes on, as in "2m 5s".
                let mut on = rest.clone();
                let more = matches!(on.next(), Some('h' | 'm'))
                    && on.next() == Some(' ')
                    && on.next().is_some_and(|c| c.is_ascii_digit());
                if !more {
                    break;
                }
                (rest, col) = (on, col + 3);
            }
        } else if ('⠀'..='⣿').contains(&c) {
            // What turns while something is at work.
            is = '⠿';
        }
        out.push((is, from, col));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line::TEXT;

    #[test]
    fn what_counts_on_is_still_the_same() {
        let l = |t: &str| Line::of(t, TEXT);
        let was = l("Chat · ⠋ Working 59s, Esc stops");
        let at = |now: &str| still(&was, (9, 20), &l(now));
        assert_eq!(at("Chat · ⠙ Working 60s, Esc stops"), Some((9, 20)));
        assert_eq!(at("Chat · ⠙ Working 1m 0s, Esc stops"), Some((9, 22)));
        assert_eq!(at("All · ⠙ Working 7s, Esc stops"), Some((8, 18)));
        assert_eq!(at("Chat · / commands"), None);
    }
}
