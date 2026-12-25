//! What the agent writes, beside the conversation, as it writes it.

use cheaphand_view::doc::{Doc, Mark};
use cheaphand_view::pair::{Pair, Pairing};
use cheaphand_view::{Token, clean, highlight};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;

use crate::line::{FAINT, Ground, Ink, Look, QUIET, TEXT, fit, width_of};
use crate::theme::Theme;

/// Rows that a step of the wheel goes.
const STEP: usize = 3;

#[derive(Default)]
pub(crate) struct Beside {
    pub pair: Pair,
    /// The first row that shows, how many do, and which move of the agent's was followed last.
    top: usize,
    rows: usize,
    moved: u64,
    /// The names in the head, each with the columns that it takes.
    names: Vec<(u16, u16, usize)>,
    follow_from: u16,
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn mark_of(m: Mark) -> (&'static str, Look, Ground) {
    match m {
        Mark::Plain => (" ", FAINT, Ground::None),
        Mark::Coming => ("+", Look::of(Ink::Ok), Ground::Added),
        Mark::New => ("▎", Look::of(Ink::Ok), Ground::None),
        Mark::Going => ("-", Look::of(Ink::Danger), Ground::Removed),
    }
}

/// Without letters that take more room than they show, or none.
fn plain(s: &str) -> String {
    clean(s).replace('\t', "    ")
}

impl Beside {
    /// Has the place that the agent is at in view, with some lines around it.
    fn go_along(&mut self) {
        let Some(d) = self.pair.doc() else { return };
        if self.moved != self.pair.moved {
            self.moved = self.pair.moved;
            if let Some(at) = d.place() {
                let (first, last) = (self.top, (self.top + self.rows).saturating_sub(4));
                if at < first || at > last {
                    self.top = (at + 1).saturating_sub(self.rows / 2);
                }
            }
        }
        self.top = self.top.min(d.len().saturating_sub(self.rows));
    }

    pub fn mouse(&mut self, m: MouseEvent) {
        let up = match m.kind {
            MouseEventKind::ScrollUp => true,
            MouseEventKind::ScrollDown => false,
            MouseEventKind::Down(MouseButton::Left) if m.row == 0 => {
                if m.column >= self.follow_from {
                    self.pair.act(Pairing::Follow(!self.pair.follow));
                } else if let Some(n) = self.names.iter().find(|n| (n.0..n.1).contains(&m.column)) {
                    let to = n.2;
                    self.pair.act(Pairing::Front(to));
                    self.show_place();
                }
                return;
            }
            _ => return,
        };
        // Whoever scrolls wants to look at something else.
        self.pair.act(Pairing::Follow(false));
        self.top = if up {
            self.top.saturating_sub(STEP)
        } else {
            self.top + STEP
        };
    }

    fn show_place(&mut self) {
        let at = self.pair.doc().and_then(Doc::place).unwrap_or(0);
        self.top = (at + 1).saturating_sub(self.rows / 2);
    }

    pub fn draw(&mut self, buf: &mut Buffer, area: Rect, theme: &Theme) {
        self.rows = area.height.saturating_sub(2) as usize;
        self.go_along();
        self.head(buf, area, theme);
        let put = |buf: &mut Buffer, x: u16, y: u16, text: &str, look: Look| {
            let left = area.right().saturating_sub(x) as usize;
            buf.set_stringn(x, y, text, left, theme.style(look)).0
        };
        let Some(d) = self.pair.doc() else {
            let text = "What the agent writes shows here.";
            put(buf, area.x + 1, area.y + 2, text, FAINT);
            return;
        };
        let caret = d.caret();
        let digits = d.len().to_string().len().max(3);
        let room = (area.width as usize).saturating_sub(digits + 4);
        // Where something is written stays in view, also at the end of a long line.
        let at = caret.map_or(0, |(row, byte)| {
            let text = d.row(row).map_or("", |r| r.text);
            width_of(&plain(text.get(..byte).unwrap_or(text)))
        });
        let skip = (at + 2).saturating_sub(room);
        for (i, y) in (area.y + 1..area.bottom() - 1).enumerate() {
            let Some(r) = d.row(self.top + i) else { break };
            let (mark, look, ground) = mark_of(r.mark);
            let number = r.number.map(|n| n.to_string()).unwrap_or_default();
            let x = put(buf, area.x, y, &format!(" {number:>digits$} "), FAINT);
            let mut x = put(buf, x, y, mark, look);
            let from = x;
            let text = plain(r.text);
            let mut past = skip;
            for (token, piece) in highlight(d.lang(), &text) {
                let look = match r.mark {
                    Mark::Going => QUIET,
                    _ if token == Token::Plain => TEXT,
                    _ => Look::of(Ink::Code(token)),
                };
                let mut piece = piece;
                while past > 0 && !piece.is_empty() {
                    let n = piece.chars().next().map_or(1, char::len_utf8);
                    past = past.saturating_sub(width_of(&piece[..n]).max(1));
                    piece = &piece[n..];
                }
                x = put(buf, x, y, piece, look);
            }
            if caret.is_some_and(|c| c.0 == self.top + i) {
                let col = from + (at - skip) as u16;
                if col < area.right() {
                    let mut here = TEXT;
                    here.reverse = true;
                    let under = text.chars().nth(at).unwrap_or(' ');
                    put(buf, col, y, &under.to_string(), here);
                }
            }
            if let Some(s) = theme.ground(ground) {
                buf.set_style(Rect::new(area.x, y, area.width, 1), s);
            }
        }
        let saved = match () {
            () if caret.is_some() => "Writing, not saved yet",
            () if d.pending() => "Not saved yet",
            () => "",
        };
        let y = area.bottom() - 1;
        let room = (area.width as usize).saturating_sub(saved.len() + 4);
        let path = fit(&d.path, room);
        let left = area.width as usize;
        buf.set_stringn(area.x + 1, y, path, left, theme.style(FAINT));
        let x = area.right().saturating_sub(saved.len() as u16 + 1);
        let look = theme.style(Look::of(Ink::Accent));
        buf.set_stringn(x, y, saved, left, look);
    }

    /// The files, and whether it goes along with the agent.
    fn head(&mut self, buf: &mut Buffer, area: Rect, theme: &Theme) {
        self.names.clear();
        let word = if self.pair.follow {
            "Following"
        } else {
            "Follow"
        };
        self.follow_from = area.width.saturating_sub(word.len() as u16 + 1);
        let look = if self.pair.follow {
            FAINT
        } else {
            Look::of(Ink::Accent)
        };
        let end = area.x + self.follow_from;
        buf.set_string(end, area.y, word, theme.style(look));
        // The one in view always shows, whatever is left out before it.
        let docs = &self.pair.docs;
        let wide = |d: &Doc| width_of(name_of(&d.path)) + 4;
        let room = self.follow_from.saturating_sub(2) as usize;
        let mut first = self.pair.at.min(docs.len().saturating_sub(1));
        let mut used = docs.get(first).map_or(0, wide);
        while first > 0 && used + wide(&docs[first - 1]) <= room {
            first -= 1;
            used += wide(&docs[first]);
        }
        let mut x = area.x + 1;
        for (i, d) in docs.iter().enumerate().skip(first) {
            let left = end.saturating_sub(x + 1) as usize;
            if left < 4 {
                break;
            }
            let look = if i == self.pair.at {
                TEXT.bold()
            } else {
                FAINT
            };
            let name = fit(name_of(&d.path), left.min(40));
            let from = x;
            (x, _) = buf.set_stringn(x, area.y, name, left, theme.style(look));
            if d.pending() {
                let dot = theme.style(Look::of(Ink::Accent));
                (x, _) = buf.set_stringn(x, area.y, " •", left, dot);
            }
            self.names.push((from - area.x, x - area.x, i));
            x += 2;
        }
    }
}
