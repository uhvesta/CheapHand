//! The tree as it is drawn.

use cheaphand_protocol::{Intent, SessionEntry, WhyKind};
use cheaphand_view::intents::{AT_ONCE, Mark, Row, Tree, is_through};
use crossterm::event::KeyCode;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};

use super::entry::Of;
use super::page::{ACCENT, OK, Page, WARN, What, begin, ends, listed};
use super::{Planner, View, small, wait_line};
use crate::both::put;
use crate::line::{FAINT, Line, Look, QUIET, TEXT, fit, width_of, wrap};
use crate::theme::Theme;

/// From this many rows on there is room for more than the tree.
const ROOMY: u16 = 14;

/// The sign of a session and its color.
pub(super) const fn sign(m: Mark) -> (&'static str, Look) {
    match m {
        Mark::Chat => (" ", TEXT),
        Mark::Busy => ("●", ACCENT),
        Mark::Draft => ("·", QUIET),
        Mark::Ready => ("○", TEXT),
        Mark::Working => ("◐", ACCENT),
        Mark::NeedsYou => ("?", WARN),
        Mark::Done => ("✓", OK),
    }
}

/// The lines of a tree in which nothing is folded that go with `words`, and those above them.
pub(super) fn found(tree: &Tree, sessions: &[SessionEntry], words: &str) -> Vec<Row> {
    let mut t = Tree::default();
    t.take(tree.all.clone());
    t.with(sessions);
    for r in t.rows().iter().filter(|r| r.through > 0) {
        t.turn_through(&r.id);
    }
    let mut out = Vec::new();
    // How deep the last one is that was kept: the next one that is less deep stands over it.
    let mut above = 0;
    for r in t.rows().into_iter().rev().filter(|r| r.through == 0) {
        if r.deep < above || r.title.to_lowercase().contains(words) {
            above = r.deep;
            out.push(r);
        }
    }
    out.reverse();
    out
}

impl Planner {
    /// The mark of a session, also of one whose line doesn't show.
    pub(super) fn mark_of(&self, i: &Intent) -> Mark {
        match (Mark::of(i), self.tree.session(&i.id)) {
            (Mark::Chat, Some(s)) if s.asks => Mark::NeedsYou,
            (Mark::Chat, Some(s)) if s.working => Mark::Busy,
            (m, _) => m,
        }
    }

    /// How a session with an intent is, in a word or two.
    pub(super) fn state(&self, r: &Row) -> (String, Look) {
        let (_, look) = sign(r.mark);
        let i = self.tree.all.get(&r.id);
        match r.mark {
            Mark::NeedsYou if i.is_some_and(says_done) => ("says it's done".to_owned(), OK),
            Mark::Draft if r.settle => ("next to settle".to_owned(), QUIET),
            Mark::Draft if r.needs => ("needs intent".to_owned(), QUIET),
            Mark::Working if !r.says.is_empty() => (small(&r.says), look),
            Mark::Ready if r.next => ("next".to_owned(), QUIET),
            Mark::Ready if !r.says.is_empty() => (small(&r.says), QUIET),
            Mark::Draft | Mark::Ready | Mark::Done => (small(r.mark.word()), QUIET),
            m => (small(m.word()), look),
        }
    }

    /// What stands behind a title in the tree. The signs say most of it, so the word for one is only
    /// there on the line that is chosen.
    fn beside(&self, r: &Row, on: bool) -> (String, Look) {
        let i = self.tree.all.get(&r.id);
        match r.mark {
            _ if r.through > 0 => (String::new(), FAINT),
            _ if r.id == self.main && !on => ("you are here".to_owned(), FAINT),
            Mark::NeedsYou if i.is_some_and(|i| i.plain) => ("asks you something".to_owned(), WARN),
            Mark::NeedsYou if !i.is_some_and(says_done) && !r.says.is_empty() => {
                (r.says.clone(), WARN)
            }
            Mark::Draft | Mark::Ready if !r.says.is_empty() && !r.needs && !r.settle => {
                (small(&r.says), FAINT)
            }
            Mark::Draft | Mark::Done if !on && !r.needs && !r.settle => (String::new(), FAINT),
            Mark::Ready if !on && !r.next => (String::new(), FAINT),
            Mark::Chat if !r.says.is_empty() => (r.says.clone(), FAINT),
            _ => {
                let (text, look) = self.state(r);
                (text, if look == QUIET { FAINT } else { look })
            }
        }
    }

    /// Whether the hand-offs show that line `n` stands for.
    fn is_unfolded(&self, n: usize) -> bool {
        let r = &self.rows[n];
        let mut before = self.rows[..n].iter().rev().take_while(|o| o.deep >= r.deep);
        let is = |o: &Row| o.deep == r.deep && self.tree.session(&o.id).is_some_and(is_through);
        before.any(is)
    }

    fn line(&self, n: usize, width: usize) -> Line {
        let r = &self.rows[n];
        // While a new one is typed, the line that it is typed in is the chosen one.
        let on = self.chosen_row() == Some(n) && self.new_place().is_none();
        let open = if r.through > 0 {
            Some(self.is_unfolded(n))
        } else {
            r.open
        };
        let mut l = Line::of(" ".repeat(indent(r.deep, width)), TEXT);
        l.add(
            match open {
                Some(true) => "▾ ",
                Some(false) => "▸ ",
                None => "  ",
            },
            QUIET,
        );
        let (sign, look) = sign(r.mark);
        l.add(sign, look);
        l.add(" ", TEXT);
        let (says, says_look) = self.beside(r, on);
        // The title keeps at least two thirds of what there is, if it needs that much.
        let left = width.saturating_sub(l.width() + 3);
        let least = width_of(&says).min(left / 3);
        let title = fit(
            &r.title,
            left.saturating_sub(least + 2 * usize::from(least > 0)),
        );
        let look = match r.mark {
            _ if on => ACCENT.bold(),
            _ if r.unread => TEXT.bold(),
            Mark::Done => QUIET,
            _ => TEXT,
        };
        let room = left.saturating_sub(width_of(&title) + 2);
        l.add(title, look);
        if !says.is_empty() && room > 3 {
            l.add(format!("  {}", fit(&says, room)), says_look);
        }
        listed(l, on)
    }

    /// The lines over the tree: what waits in the inbox, and whether agents take what is ready.
    fn top(&self, width: usize) -> Page {
        let mut p = Page::default();
        if self.waiting() > 0 {
            let mut l = Line::of("  Inbox  ", TEXT.bold());
            l.add(wait_line(self.waiting()), WARN);
            p.add(l, What::Key(KeyCode::Char('i')));
        }
        if !self.tree.is_used() {
            return p;
        }
        let t = &self.tree.all;
        let row = p.len();
        let mut l = Line::of(if t.run { "  Pause" } else { "  Run  " }, TEXT.bold());
        p.hits
            .push((row, 0..l.width(), What::Key(KeyCode::Char('p'))));
        l.add("  ", TEXT);
        let mut press = |l: &mut Line, text: &str, key: char, look: Look| {
            let from = l.width();
            l.add(text, look);
            let key = What::Key(KeyCode::Char(key));
            p.hits.push((row, from..l.width(), key));
        };
        let least = t.at_once <= 1;
        press(&mut l, "[−]", '-', if least { FAINT } else { ACCENT });
        l.add(format!(" {} at once ", t.at_once.max(1)), TEXT);
        press(&mut l, "[+]", '+', ACCENT);
        let says = &self.runs;
        if !says.is_empty() {
            let look = if t.paused.is_empty() { QUIET } else { WARN };
            let room = width.saturating_sub(l.width() + 3);
            l.add(format!("  {}", fit(says, room)), look);
        }
        // What the number means stands beside it, or else below it.
        if l.width() + width_of(AT_ONCE) + 4 <= width {
            let about = Line::of(format!("{AT_ONCE}  "), FAINT);
            p.lines.push(ends(l, about, width));
        } else {
            p.lines.push(l);
            let about = fit(AT_ONCE, width.saturating_sub(4));
            p.lines.push(Line::of(format!("  {about}"), FAINT));
        }
        p
    }

    /// The line of the tree where a new one is typed, and how deep: behind the one it was begun at and
    /// all that shows under that.
    fn new_place(&self) -> Option<(usize, usize)> {
        let e = self.entry.as_ref()?;
        let Of::Add { by, under } = &e.of else {
            return None;
        };
        let Some(at) = { self.rows.iter() }.position(|r| r.id == *by && r.through == 0) else {
            return Some((self.rows.len(), 0));
        };
        let deep = self.rows[at].deep;
        let in_it = self.rows[at + 1..].iter().take_while(|r| r.deep > deep);
        Some((at + 1 + in_it.count(), deep + usize::from(*under)))
    }

    /// The lines of the tree that there is room for, and the caret where a title is typed.
    fn tree_page(&mut self, width: usize, room: usize) -> (Page, Option<(usize, usize)>) {
        let new = self.new_place();
        let len = self.rows.len() + usize::from(new.is_some());
        let at = new.map(|n| n.0).or_else(|| self.chosen_row());
        self.from = begin(self.from, at.filter(|_| self.follow), len, room);
        let mut p = Page::default();
        let mut caret = None;
        for n in self.from..len.min(self.from + room) {
            let r = match new {
                Some((at, deep)) if at == n => {
                    let mut l = Line::of("› ", ACCENT.bold());
                    l.add(" ".repeat(indent(deep, width) + 2), TEXT);
                    l.add("· ", ACCENT);
                    if let Some((l, col)) = self.typed_in(l, "What is it for?", width) {
                        caret = Some((p.len(), col));
                        p.lines.push(l);
                    }
                    continue;
                }
                Some((at, _)) if at < n => n - 1,
                _ => n,
            };
            let row = &self.rows[r];
            if row.open.is_some() || row.through > 0 {
                let from = 2 + indent(row.deep, width);
                p.hits.push((p.len(), from..from + 2, What::Fold(r)));
            }
            p.add(self.line(r, width), What::Row(r));
        }
        (p, caret)
    }

    fn head(&mut self, width: usize) -> (Line, Option<usize>) {
        let mut head = Line::of("Sessions  ", TEXT.bold());
        if self.entry.as_ref().is_some_and(|e| e.of == Of::Find) {
            head.add("/ ", ACCENT.bold());
            if let Some((l, col)) = self.typed_in(head.clone(), "words in the title", width) {
                return (l, Some(col));
            }
        }
        head.add(self.tree.sum(), QUIET);
        (head, None)
    }

    pub(super) fn draw_tree(
        &mut self,
        buf: &mut Buffer,
        area: Rect,
        theme: &Theme,
    ) -> Option<Position> {
        let width = area.width as usize;
        let (head, sought) = self.head(width.saturating_sub(4));
        let (mut mid, typed) = self.frame(buf, area, theme, &head);
        if area.height >= ROOMY {
            let top = self.top(width);
            let rows = top.len() as u16;
            if rows > 0 && mid.height > rows + 4 {
                self.hits.extend(top.draw(buf, mid, 0, theme));
                mid.y += rows + 1;
                mid.height -= rows + 1;
            }
        }
        let (page, caret) = self.tree_page(width, mid.height as usize);
        if page.len() == 0 {
            let text = if !self.tree.known {
                "Asking for it…"
            } else if self.sought().is_empty() {
                "Nothing here yet. a adds a session with an intent, and what done means is found out there."
            } else {
                "No session has these words in its title."
            };
            let lines = wrap(text, width.saturating_sub(4), QUIET);
            let lines = lines.into_iter().map(|l| l.after("  ", TEXT)).collect();
            let p = Page {
                lines,
                ..Page::default()
            };
            p.draw(buf, mid, 0, theme);
        }
        self.hits.extend(page.draw(buf, mid, 0, theme));
        let own = caret.map(|(row, col)| Position::new(mid.x + col as u16, mid.y + row as u16));
        let head = sought.map(|col| Position::new(area.x + 2 + col as u16, area.y));
        let inside = |p: Position| Position::new(p.x.min(area.right() - 1), p.y);
        typed.or(own).or(head).map(inside)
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
        put(buf, area, &head.clone().after("  ", TEXT), theme);
        let mut below = Page::default();
        let mut caret = None;
        if let Some((p, at)) = self.draw_entry(width) {
            caret = Some(at);
            below.take(p, 0);
        } else if self.view != View::Inbox
            && self.entry.is_none()
            && let Some(p) = self.asks(width)
        {
            below.take(p, 0);
        }
        let says = self.saying().or(self.away.as_deref());
        let says = says.map(|s| fit(s, width.saturating_sub(4)));
        below
            .lines
            .push(Line::of(format!("  {}", says.unwrap_or_default()), WARN));
        below.take(self.foot(width.saturating_sub(4)), 2);
        // In a low window the last lines say the most.
        let most = (area.height as usize).saturating_sub(4);
        let skip = below.len().saturating_sub(most);
        self.cut |= skip > 0;
        let height = (below.len() - skip) as u16;
        let y = area.bottom() - height;
        let foot = Rect::new(area.x, y, area.width, height);
        self.hits.extend(below.draw(buf, foot, skip, theme));
        let caret = caret.and_then(|(row, col)| {
            let row = row.checked_sub(skip)? as u16;
            let x = (area.x + col as u16).min(area.right() - 1);
            Some(Position::new(x, y + row))
        });
        let mid = Rect::new(area.x, area.y + 2, area.width, y - area.y - 2);
        (mid, caret)
    }
}

/// How far to the right one stands. In a narrow window the deepest ones stand below each other, so
/// that there is room for their titles.
fn indent(deep: usize, width: usize) -> usize {
    (deep * 2).min(width / 3)
}

pub(super) fn says_done(i: &Intent) -> bool {
    let kind = i.why.as_ref().map(|w| w.kind);
    kind.is_some_and(|k| matches!(k, WhyKind::SaysDone | WhyKind::AllDone | WhyKind::Review))
}
