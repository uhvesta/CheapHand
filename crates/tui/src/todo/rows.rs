//! The tree as it is drawn.

use cheaphand_protocol::{Item, WhyKind};
use cheaphand_view::todo::{Mark, Row};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};

use super::entry::Of;
use super::page::{ACCENT, OK, Page, WARN, What, begin, chosen, ends};
use super::{Planner, View};
use crate::both::put;
use crate::line::{FAINT, Line, Look, QUIET, TEXT, fit, wrap};
use crate::theme::Theme;

/// The sign of an item and its color.
pub(super) const fn sign(m: Mark) -> (&'static str, Look) {
    match m {
        Mark::Draft => ("·", QUIET),
        Mark::Ready => ("○", TEXT),
        Mark::Working => ("●", ACCENT),
        Mark::NeedsYou => ("?", WARN),
        Mark::Done => ("✓", OK),
        Mark::Dropped => ("×", FAINT),
    }
}

/// `text` as it goes on in a sentence.
fn small(text: &str) -> String {
    let mut all = text.chars();
    let first = all.next().map(char::to_lowercase);
    first.into_iter().flatten().chain(all).collect()
}

impl Planner {
    /// What stands at the end of a line of the tree.
    pub(super) fn state(&self, r: &Row) -> (String, Look) {
        let i = self.tree.todo.item(r.id);
        let (_, look) = sign(r.mark);
        let word = small(r.mark.word());
        match r.mark {
            Mark::Working => match r.says.split_once(':') {
                Some((step, _)) => (format!("{word}, {}", small(step)), look),
                None => (word, look),
            },
            Mark::NeedsYou if i.is_some_and(says_done) => ("says it's done".to_owned(), OK),
            Mark::Draft => match i.and_then(|i| i.proposal.as_ref()) {
                Some(p) if !p.items.is_empty() => (format!("{} proposed", p.items.len()), ACCENT),
                Some(_) => ("proposed".to_owned(), ACCENT),
                None => (word, look),
            },
            Mark::Ready if r.next => ("next".to_owned(), TEXT),
            Mark::Ready if !r.says.is_empty() => (small(&r.says), QUIET),
            Mark::Ready => (word, QUIET),
            _ => (word, look),
        }
    }

    fn row(&self, r: &Row, width: usize) -> Line {
        let (sign, look) = sign(r.mark);
        let sign = match r.open {
            Some(true) => "▾",
            Some(false) => "▸",
            None => sign,
        };
        let mut l = Line::of(" ".repeat(1 + r.deep * 2), TEXT);
        l.add(sign, look);
        l.add(" ", TEXT);
        let (state, state_look) = self.state(r);
        // The title keeps at least half of what there is.
        let left = width.saturating_sub(l.width() + 1);
        let state = fit(&state, left / 2);
        let state = Line::of(state + " ", state_look);
        let over = matches!(r.mark, Mark::Done | Mark::Dropped);
        let title = fit(&r.title, left.saturating_sub(state.width() + 1));
        l.add(title, if over { QUIET } else { TEXT });
        ends(l, state, width)
    }

    /// Whether agents take what is next, and what needs the user.
    fn sum(&self) -> String {
        let t = &self.tree.todo;
        let mut out = match (t.run, t.paused.as_str()) {
            (true, _) => format!("running, {} at once", t.at_once.max(1)),
            (false, "") => "paused".to_owned(),
            (false, why) => format!("paused: {}", why.trim_end_matches('.')),
        };
        match t.needing_you() {
            0 => {}
            1 => out.push_str(", 1 needs you"),
            n => out.push_str(&format!(", {n} need you")),
        }
        out
    }

    /// All lines, the row of the chosen one, and the caret where a title is typed.
    fn tree_page(&mut self, width: usize) -> (Page, Option<usize>, Option<(usize, usize)>) {
        let mut p = Page::default();
        let mut at = None;
        let mut caret = None;
        let rows = self.tree.rows();
        // A new one stands behind the chosen one and all that shows under it.
        let new = self.entry.as_ref().and_then(|e| match e.of {
            Of::Add { by, under } => Some((by, under)),
            _ => None,
        });
        let place = new.map(|(by, under)| {
            let Some(at) = rows.iter().position(|r| r.id == by) else {
                return (rows.len(), 0);
            };
            let deep = rows[at].deep;
            let in_it = rows[at + 1..].iter().take_while(|r| r.deep > deep);
            (at + 1 + in_it.count(), deep + usize::from(under))
        });
        for n in 0..=rows.len() {
            if let Some((_, deep)) = place.filter(|p| p.0 == n)
                && let Some((l, col)) = self.new_row(deep, width)
            {
                (at, caret) = (Some(p.len()), Some((p.len(), col)));
                p.lines.push(l);
            }
            let Some(r) = rows.get(n) else { break };
            let mut l = self.row(r, width);
            if r.id == self.tree.at && new.is_none() {
                at = Some(p.len());
                l = chosen(&l, width);
            }
            if r.open.is_some() {
                let from = 1 + r.deep * 2;
                p.hits.push((p.len(), from..from + 2, What::Fold(r.id)));
            }
            p.add(l, What::Row(r.id));
        }
        (p, at, caret)
    }

    pub(super) fn draw_tree(
        &mut self,
        buf: &mut Buffer,
        area: Rect,
        theme: &Theme,
    ) -> Option<Position> {
        let area = Rect::new(area.x + 1, area.y, area.width - 2, area.height);
        let width = area.width as usize;
        let mut head = Line::of("Todo", TEXT.bold());
        if self.tree.is_used() {
            head.add(format!("  {}", self.sum()), QUIET);
        }
        let (page, at, caret) = self.tree_page(width);
        let (mid, typed) = self.frame(buf, area, theme, &head);
        let room = mid.height as usize;
        self.from = begin(self.from, at.filter(|_| self.follow), page.len(), room);
        if page.len() == 0 {
            let text = if self.tree.known {
                "Nothing here yet. a adds the first item, and its chat works out what done means."
            } else {
                "Asking for it…"
            };
            let lines = wrap(text, width, QUIET);
            let p = Page {
                lines,
                ..Page::default()
            };
            p.draw(buf, mid, 0, theme);
        }
        self.hits.extend(page.draw(buf, mid, self.from, theme));
        let own = caret.map(|(row, col)| (row.saturating_sub(self.from), col));
        let own = own.map(|(row, col)| Position::new(mid.x + col as u16, mid.y + row as u16));
        typed.or(own)
    }

    /// Draws what stands around the lines of a screen: its head, and at the foot the keys with what
    /// is typed or asked above them. Gives what is left in between, and the caret if it is in there.
    pub(super) fn frame(
        &mut self,
        buf: &mut Buffer,
        area: Rect,
        theme: &Theme,
        head: &Line,
    ) -> (Rect, Option<Position>) {
        let width = area.width as usize;
        put(buf, area, head, theme);
        let foot = self.foot(width);
        let mut below = Page::default();
        let mut caret = None;
        if let Some((p, at)) = self.draw_entry(width) {
            caret = Some(at);
            below.take(p, 0);
        } else if self.view != View::Inbox
            && let Some(p) = self.asks(width)
        {
            below.take(p, 0);
        }
        below.lines.push(match self.saying() {
            Some(s) => Line::of(fit(s, width), WARN),
            None => Line::default(),
        });
        below.take(foot, 0);
        // In a low window the last lines say the most.
        let most = (area.height as usize).saturating_sub(4);
        let skip = below.len().saturating_sub(most);
        let height = (below.len() - skip) as u16;
        let y = area.bottom() - height;
        let hits = below.draw(buf, Rect::new(area.x, y, area.width, height), skip, theme);
        self.hits.extend(hits);
        let caret = caret.and_then(|(row, col)| {
            let row = row.checked_sub(skip)? as u16;
            let x = (area.x + col as u16).min(area.right() - 1);
            Some(Position::new(x, y + row))
        });
        let mid = Rect::new(area.x, area.y + 2, area.width, y - area.y - 2);
        (mid, caret)
    }
}

fn says_done(i: &Item) -> bool {
    let kind = i.why.as_ref().map(|w| w.kind);
    kind.is_some_and(|k| matches!(k, WhyKind::SaysDone | WhyKind::AllDone | WhyKind::Review))
}
