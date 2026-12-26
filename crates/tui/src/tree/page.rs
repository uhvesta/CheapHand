//! Lines with what can be clicked in them.

use std::ops::Range;

use crossterm::event::KeyCode;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};

use crate::both::put;
use crate::line::{Ground, Ink, Line, Look, QUIET, Span, TEXT, width_of};
use crate::theme::Theme;

pub(super) const ACCENT: Look = Look::of(Ink::Accent);
pub(super) const WARN: Look = Look::of(Ink::Warn);
pub(super) const OK: Look = Look::of(Ink::Ok);

/// What a click is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum What {
    Key(KeyCode),
    /// A line of the tree, and the mark that folds it.
    Row(usize),
    Fold(usize),
    /// A session that stands under the one in view.
    Under(String),
    /// A line of the inbox.
    Waits(usize),
    Link(u64),
}

#[derive(Debug, Clone)]
pub(super) struct Hit {
    pub area: Rect,
    pub what: What,
}

impl Hit {
    pub fn holds(&self, at: Position) -> bool {
        self.area.contains(at)
    }
}

#[derive(Debug, Default)]
pub(super) struct Page {
    pub lines: Vec<Line>,
    /// The row, the columns and what is there. The first that fits counts.
    pub hits: Vec<(usize, Range<usize>, What)>,
}

impl Page {
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Adds a line that is `what` from end to end.
    pub fn add(&mut self, l: Line, what: What) {
        self.hits.push((self.lines.len(), 0..usize::MAX, what));
        self.lines.push(l);
    }

    /// Adds another below, so many columns in.
    pub fn take(&mut self, other: Self, right: usize) {
        let row = self.lines.len();
        let blank = " ".repeat(right);
        self.lines
            .extend(other.lines.into_iter().map(|l| l.after(&blank, TEXT)));
        let moved = |(r, c, w): (usize, Range<usize>, What)| {
            (row + r, c.start + right..c.end.saturating_add(right), w)
        };
        self.hits.extend(other.hits.into_iter().map(moved));
    }

    /// Draws it from line `from` on, and gives where that can be clicked.
    pub fn draw(&self, buf: &mut Buffer, area: Rect, from: usize, theme: &Theme) -> Vec<Hit> {
        let shown = self.lines.iter().skip(from).take(area.height as usize);
        for (y, l) in (area.y..).zip(shown) {
            put(buf, Rect::new(area.x, y, area.width, 1), l, theme);
        }
        let hit = |(row, cols, what): &(usize, Range<usize>, What)| {
            let y = u16::try_from(row.checked_sub(from)?).ok()?;
            let width = area.width as usize;
            let (a, b) = (cols.start.min(width) as u16, cols.end.min(width) as u16);
            (y < area.height && a < b).then(|| Hit {
                area: Rect::new(area.x + a, area.y + y, b - a, 1),
                what: what.clone(),
            })
        };
        self.hits.iter().filter_map(hit).collect()
    }
}

/// `inner` with a line at its left, as the message box and what is asked in its place have it.
pub(super) fn barred(inner: Page, look: Look) -> Page {
    let mut out = Page::default();
    out.take(inner, 2);
    for l in &mut out.lines {
        if let Some(s) = l.spans.first_mut() {
            s.text.replace_range(..2, "");
        }
        l.spans.insert(
            0,
            Span {
                text: "┃ ".to_owned(),
                look,
            },
        );
        l.ground = Ground::Sheet;
    }
    out
}

/// Names of what a click does, as the keys at the foot of a window have them: each key with what it
/// does.
pub(super) fn keys<'a>(
    all: impl IntoIterator<Item = (KeyCode, &'a str, &'a str)>,
    width: usize,
) -> Page {
    let mut out = Page::default();
    let mut l = Line::default();
    for (code, name, does) in all {
        let wide = width_of(name) + 1 + width_of(does);
        if l.width() > 0 && l.width() + 3 + wide > width {
            out.lines.push(std::mem::take(&mut l));
        }
        if l.width() > 0 {
            l.add(" · ", QUIET);
        }
        let from = l.width();
        l.add(name, QUIET.bold());
        l.add(format!(" {does}"), QUIET);
        if code != KeyCode::Null {
            out.hits
                .push((out.lines.len(), from..l.width(), What::Key(code)));
        }
    }
    out.lines.push(l);
    out
}

/// A line with something at its right end, which goes first where there is no room for both.
pub(super) fn ends(left: Line, right: Line, width: usize) -> Line {
    let gap = width.saturating_sub(left.width() + right.width());
    if gap == 0 || right.spans.is_empty() {
        return left;
    }
    let mut l = left;
    l.add(" ".repeat(gap), TEXT);
    l.spans.extend(right.spans);
    l
}

/// A line of a list, two columns in, or with the mark of the one that is chosen.
pub(super) fn listed(l: Line, on: bool) -> Line {
    let mut l = l.after(if on { "› " } else { "  " }, ACCENT.bold());
    if on {
        l.ground = Ground::Chosen;
    }
    l
}

/// Where a list of `len` lines begins so that line `at` is in view, which `from` is kept near.
pub(super) fn begin(from: usize, at: Option<usize>, len: usize, room: usize) -> usize {
    let from = match at {
        Some(at) if at < from => at,
        Some(at) if at >= from + room => at + 1 - room,
        _ => from,
    };
    from.min(len.saturating_sub(room))
}
