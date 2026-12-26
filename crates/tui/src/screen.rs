//! The state behind the window: the chat, where the transcript is scrolled to, what is selected,
//! and the message box.

use cheaphand_view::{Body, Chat, Effect, Shown};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};

use crate::blocks::Drawn;
use crate::editor::Editor;
use crate::line::{Line, Look, QUIET, fit, width_of};
use crate::peek::Peek;
use crate::select::{Hit, Press, Selection, Tap, Target};
use crate::theme::Theme;
use crate::vim::Vim;

/// Most rows of the message box.
const INPUT_ROWS: usize = 8;

pub(crate) struct Screen {
    pub chat: Chat,
    pub editor: Editor,
    pub theme: Theme,
    pub vim: Vim,
    /// What the user's own command says of the session.
    pub status: Option<String>,
    /// How many things wait for the user in the inbox.
    pub waiting: usize,
    /// What a message there is for, of a chat in the todo tree. From such a one Esc goes back, also
    /// while the model is at work.
    pub hint: &'static str,
    drawn: Vec<Drawn>,

    /// Lines between the end of the transcript and the bottom of the window.
    pub up: usize,
    /// The first line in view, how many there is room for, and all the lines there are.
    pub top: usize,
    pub page: usize,
    pub total: usize,
    pub width: usize,
    /// Something was added below what is in view.
    pub fresh: bool,
    /// Everything that the user didn't fold is open, or the other way round where that is usual.
    pub whole: bool,
    /// The entry that Tab is on.
    pub cursor: Option<usize>,

    /// The keys are in view.
    pub shows_keys: bool,
    /// Ctrl-X was pressed, and the next key says what for.
    pub begun: bool,
    /// The last key cut something out of the message.
    pub just_cut: bool,
    /// A message that was set aside.
    pub aside: String,
    /// The rows of the pasted text that is open.
    pub peek: Peek,

    pub selection: Option<Selection>,
    pub pressed: Option<Press>,
    pub hits: Vec<Hit>,
    pub crept: u64,
    pub tapped: Tap,

    /// Where the message box is: its first row on screen, the first of its rows in view, and how
    /// wide it is.
    pub input: (usize, usize, usize),
    /// The question in view when this was drawn last.
    asked: String,
    /// The last time everything was laid out for another width than before.
    reflowed: bool,
}

/// A line of an entry, by the entry's key, and how many lines the entry had.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Spot {
    key: u64,
    line: usize,
    of: usize,
}

impl Screen {
    pub fn new(chat: Chat, theme: Theme) -> Self {
        Self {
            chat,
            editor: Editor::default(),
            theme,
            vim: Vim::default(),
            status: None,
            waiting: 0,
            hint: "",
            drawn: Vec::new(),
            up: 0,
            top: 0,
            page: 0,
            total: 0,
            width: 0,
            fresh: false,
            whole: false,
            cursor: None,
            shows_keys: false,
            begun: false,
            just_cut: false,
            aside: String::new(),
            peek: Peek::default(),
            selection: None,
            pressed: None,
            hits: Vec::new(),
            crept: 0,
            tapped: Tap::default(),
            input: (0, 0, 1),
            asked: String::new(),
            reflowed: false,
        }
    }

    /// What is left to do for the program around this.
    pub fn effects(&mut self) -> Vec<Effect> {
        let mut out = Vec::new();
        for e in self.chat.effects() {
            match e {
                Effect::Draft(text) => self.editor.set(&text),
                Effect::Put { at, text } => {
                    self.editor.put_at(at, &text);
                    self.typed();
                }
                e => out.push(e),
            }
        }
        out
    }

    /// Puts a message into the box, with all that was pasted into it.
    pub fn fill(&mut self, message: &str) {
        self.chat.fill(message);
        self.take_draft();
    }

    /// The box holds what the chat says that it does.
    pub fn take_draft(&mut self) {
        self.editor.set(self.chat.draft());
        self.typed();
    }

    /// The message box changed.
    pub fn typed(&mut self) {
        self.cursor = None;
        let (text, caret) = (self.editor.text(), self.editor.caret());
        if let Some((text, caret)) = self.chat.typed(text, caret) {
            self.editor.mend(text, caret);
        }
    }

    // ------------------------------------------------------------ the transcript by line

    /// The entry that line `n` belongs to, and the line in it. `None` for the empty line between
    /// two.
    pub fn entry_at(&self, n: usize) -> Option<(usize, usize)> {
        let mut at = 0;
        for (i, d) in self.drawn.iter().enumerate() {
            let h = d.lines.len();
            if n < at + h {
                return Some((i, n - at));
            }
            at += h + d.gap;
            if n < at {
                return None;
            }
        }
        None
    }

    /// The entry and the line in it that line `n` is, by the entry's key, so that it can be found
    /// again after the entries were laid out anew. The empty lines after an entry are its own.
    fn spot(&self, n: usize) -> Option<Spot> {
        let mut at = 0;
        for d in &self.drawn {
            let all = d.lines.len() + d.gap;
            if n < at + all {
                return Some(Spot {
                    key: d.key,
                    line: n - at,
                    of: d.lines.len(),
                });
            }
            at += all;
        }
        None
    }

    /// Where a place is now.
    fn line_of(&self, s: Spot) -> Option<usize> {
        let mut i = self.chat.entries.iter().position(|e| e.key == s.key)?;
        // It may share the line of one before it now.
        while i > 0 && self.drawn[i].lines.is_empty() {
            i -= 1;
        }
        let d = &self.drawn[i];
        let now = d.lines.len();
        // In a text that was laid out for another width it is as far down as it was.
        let line = if now == s.of || s.line == 0 {
            s.line
        } else if self.reflowed {
            s.line * now / s.of.max(1)
        } else {
            s.line
        };
        Some(self.first_line_of(i) + line.min((now + d.gap).saturating_sub(1)))
    }

    /// What has to stay where it is while the entries change: the first line in view, unless the
    /// window goes along with what is written.
    fn hold(&self) -> Option<Spot> {
        let held = self.selection.as_ref().is_some_and(Selection::holds);
        if self.up == 0 && !held {
            return None;
        }
        self.spot((self.total.saturating_sub(self.up)).saturating_sub(self.page))
    }

    pub fn first_line_of(&self, entry: usize) -> usize {
        self.drawn[..entry.min(self.drawn.len())]
            .iter()
            .map(|d| d.lines.len() + d.gap)
            .sum()
    }

    /// The transcript's lines `from` to `to`. One between two entries is empty.
    pub fn lines(&self, from: usize, to: usize) -> Vec<(usize, Option<&Line>)> {
        let mut out = Vec::with_capacity(to.saturating_sub(from));
        let mut at = 0;
        for d in &self.drawn {
            let h = d.lines.len();
            if at + h + d.gap > from {
                for k in from.saturating_sub(at)..h + d.gap {
                    if at + k >= to {
                        return out;
                    }
                    out.push((at + k, d.lines.get(k)));
                }
            }
            at += h + d.gap;
        }
        out
    }

    /// Lays out what changed, and keeps what is in view where it is while text is added below it.
    pub fn lay_out(&mut self, width: usize, hold: Option<Spot>) {
        self.reflowed = width != self.width;
        let mut ends = [None; 4];
        if let Some(mut s) = self.selection.take() {
            for (to, n) in ends.iter_mut().zip(s.lines()) {
                *to = self.spot(*n);
            }
            self.selection = Some(s);
        }
        let entries = &self.chat.entries;
        self.drawn.truncate(entries.len());
        self.drawn.resize_with(entries.len(), Drawn::default);
        let place = match entries.first().map(|e| &e.body) {
            Some(Body::Hello) => self.chat.place(),
            _ => String::new(),
        };
        let mut at = 0;
        while let Some(e) = entries.get(at) {
            let n = self.chat.sharing(at, self.whole);
            if n > 1 {
                let what = || self.chat.shared_line(at, n);
                self.drawn[at].share(e, width, n, what);
                self.drawn[at + 1..at + n].iter_mut().for_each(Drawn::hide);
            } else {
                let shown = self.chat.shown(at, self.whole);
                self.drawn[at].update(e, width, shown, &place, self.chat.cost(e));
            }
            at += n;
        }
        let mut total = 0;
        // Lines of what was done stand close together, and all else has an empty one between. One
        // that is opened stays where it was, so only what follows it moves.
        let mut close = false;
        // A line stands over what is new, which needs its place.
        let news = self.chat.news();
        let mut new = false;
        for (e, d) in entries.iter().zip(&mut self.drawn).rev() {
            if d.lines.is_empty() {
                d.gap = 0;
                continue;
            }
            let call = e.call().is_some();
            d.gap = usize::from(new || !(call && close && d.lines.len() == 1));
            new = news == Some(e.key);
            close = call;
            total += d.lines.len() + d.gap;
        }
        let total = total.saturating_sub(1);
        self.fresh |= self.up > 0 && total > self.total && !self.reflowed;
        self.width = width;
        self.total = total;
        if let Some(top) = hold.and_then(|h| self.line_of(h)) {
            self.up = total.saturating_sub(top + self.page);
        }
        if let Some(mut s) = self.selection.take() {
            let now = ends.map(|e| e.and_then(|e| self.line_of(e)));
            // The columns say nothing any more once lines are broken elsewhere.
            if !self.reflowed && now.iter().all(Option::is_some) {
                for (n, now) in s.lines().into_iter().zip(now) {
                    *n = now.unwrap_or(0);
                }
                self.selection = Some(s);
            }
        }
        self.cursor = self.cursor.filter(|i| *i < entries.len());
    }

    /// Opens or folds an entry, and keeps its first line where it is.
    pub fn fold(&mut self, entry: usize) {
        if !self.chat.entries.get(entry).is_some_and(|e| e.folds()) {
            return;
        }
        let (up, fresh) = (self.up, self.fresh);
        let (total, first) = (self.total, self.first_line_of(entry));
        self.chat.fold(entry, self.whole);
        self.selection = None;
        self.lay_out(self.width, None);
        let moved = self.first_line_of(entry);
        self.up = (up + self.total + first).saturating_sub(total + moved);
        self.fresh = fresh;
    }

    /// Whether all of an entry shows.
    pub fn is_open(&self, entry: usize) -> bool {
        self.chat.shown(entry, self.whole) == Shown::All
    }

    pub fn show_all(&mut self) {
        self.whole = !self.whole;
        self.chat.unfold_all();
    }

    pub fn scroll(&mut self, lines: usize, back: bool) {
        // Drawing keeps this within the transcript.
        self.up = if back {
            self.up + lines
        } else {
            self.up.saturating_sub(lines)
        };
    }

    /// Scrolls so that line `n` is at `row` of the window, or as near as that gets.
    fn bring(&mut self, n: usize, row: usize) {
        let bottom = n + self.page.saturating_sub(row);
        self.up = self.total.saturating_sub(bottom);
    }

    /// Moves to the entry before or after that can be opened or copied.
    pub fn step(&mut self, back: bool) {
        let all = &self.chat.entries;
        let dull = |i: &usize| {
            matches!(all[*i].body, Body::Note(_) | Body::Hello)
                || self.chat.is_shared(*i, self.whole)
        };
        let next = match (self.cursor, back) {
            (None, true) => (0..all.len()).rev().find(|i| !dull(i)),
            (None, false) => return,
            (Some(at), true) => (0..at).rev().find(|i| !dull(i)).or(Some(at)),
            (Some(at), false) => (at + 1..all.len()).find(|i| !dull(i)),
        };
        self.cursor = next;
        let Some(i) = next else {
            self.up = 0;
            return;
        };
        let first = self.first_line_of(i);
        if first < self.top || first >= self.top + self.page {
            self.bring(first, self.page / 3);
        }
    }

    /// Goes to a place that was found, or an entry that is to be shown.
    fn go_there(&mut self) {
        if let Some(i) = self.chat.reveal.take() {
            let news = self.chat.news();
            if news.is_some() && news == self.chat.entries.get(i).map(|e| e.key) {
                self.bring(self.first_line_of(i), 2);
            } else {
                self.cursor = Some(i);
                self.bring(self.first_line_of(i), 0);
            }
        }
        let Some(f) = self.chat.found.take() else {
            return;
        };
        let words = self.chat.words_sought().to_owned();
        let first = self.first_line_of(f.entry);
        // A place that is broken over two lines, or not shown at all, has none of its own.
        let mut at = first;
        let mut mark = None;
        let mut seen = 0;
        'all: for (k, l) in self.drawn[f.entry].lines.iter().enumerate() {
            let t = l.text().to_lowercase();
            for (b, _) in t.match_indices(&words) {
                let col = width_of(&t[..b]);
                at = first + k;
                mark = Some((col, col + width_of(&words)));
                if seen == f.nth {
                    break 'all;
                }
                seen += 1;
            }
        }
        self.selection = mark.map(|(a, b)| Selection::over(at, a, b));
        self.bring(at, self.page / 2);
    }

    // ------------------------------------------------------------ drawing

    /// Draws the window, and says where the caret is.
    pub fn draw(&mut self, buf: &mut Buffer) -> Option<Position> {
        let area = buf.area;
        let (width, height) = (area.width as usize, area.height as usize);
        self.hits.clear();
        if width < 10 || height < 6 {
            return None;
        }
        // A question is news: it is shown wherever the window was scrolled to.
        let asked = self.chat.questions.first().map_or("", |q| &q.id);
        if asked != self.asked {
            self.asked = asked.to_owned();
            if !asked.is_empty() {
                self.up = 0;
            }
        }
        let box_width = width - 3;
        let pills = self.chat.pastes().spans(self.editor.text());
        let pills: Vec<_> = pills.into_iter().map(|p| p.0).collect();
        let (rows, caret_row, caret_col) = self.editor.view(box_width, &pills);
        let shown = rows.len().clamp(1, INPUT_ROWS.min(height / 3).max(1));
        // The row with the caret stays in view.
        let first = (caret_row + 1).saturating_sub(shown);
        let fixed = shown + 2;
        let below = self.below(width, height - fixed - 1);
        self.creep();
        let hold = self.hold();
        self.page = height - fixed - below.len();
        self.lay_out(width, hold);
        self.go_there();
        self.up = self.up.min(self.total.saturating_sub(self.page));
        if self.up == 0 {
            self.fresh = false;
        }
        let end = self.total - self.up;
        self.top = end.saturating_sub(self.page);
        self.stretch();

        self.draw_transcript(buf, end);
        let mut y = self.page;
        self.put(buf, y, &self.rule(width));
        if self.up > 0 {
            self.hits.push(Hit::new(y, 0..width, Target::Down));
        }
        y += 1;
        // The rows of a list or a question are known only now.
        for h in &mut self.hits {
            if h.what != Target::Down {
                h.row += y;
            }
        }
        for l in &below {
            self.put(buf, y, l);
            y += 1;
        }
        self.input = (y, first, box_width);
        self.draw_box(buf, y, &rows[first..first + shown], first == 0);
        let caret = Position {
            x: (2 + caret_col).min(width - 1) as u16,
            y: (y + caret_row - first) as u16,
        };
        self.draw_footer(buf, height - 1, width);
        self.chat.sees(self.up == 0);
        Some(caret)
    }

    fn draw_transcript(&self, buf: &mut Buffer, end: usize) {
        let under = self.cursor.map(|i| self.first_line_of(i));
        let news = self.chat.news();
        let news = news.and_then(|k| self.chat.entries.iter().position(|e| e.key == k));
        let news = news.and_then(|i| self.first_line_of(i).checked_sub(1));
        for (y, (n, line)) in self.lines(self.top, end).into_iter().enumerate() {
            if line.is_none() && news == Some(n) {
                let mut l = Line::of("── new ", crate::line::FAINT);
                l.add(
                    "─".repeat(self.width.saturating_sub(l.width() + 1)),
                    crate::line::FAINT,
                );
                self.put(buf, y, &l);
            }
            let Some(l) = line else { continue };
            let chosen = self.selection.as_ref().and_then(|s| s.span(n));
            let mut changed = None;
            if let Some((from, to)) = chosen {
                changed = Some(l.marked(from, to));
            } else if under == Some(n) && !l.spans.is_empty() {
                let mut l = l.clone();
                l.spans[0].look.reverse = true;
                changed = Some(l);
            }
            self.put(buf, y, changed.as_ref().unwrap_or(l));
        }
    }

    fn draw_box(&self, buf: &mut Buffer, y: usize, rows: &[Line], from_start: bool) {
        let mark = Look::of(crate::line::Ink::Accent).bold();
        for (i, r) in rows.iter().enumerate() {
            let sign = if i == 0 && from_start { "› " } else { "  " };
            let mut l = Line::of(sign, mark);
            if self.editor.is_empty() {
                l.add(self.placeholder(), crate::line::FAINT);
            }
            for s in &r.spans {
                l.add(s.text.as_str(), s.look);
            }
            self.put(buf, y + i, &l);
        }
    }

    fn placeholder(&self) -> &'static str {
        let c = &self.chat;
        match c.questions.first().map(|q| &q.subject) {
            Some(cheaphand_view::Subject::Permission { .. }) => "Or say what to do instead",
            Some(cheaphand_view::Subject::Question { .. }) => "Or answer in your own words",
            None if !self.hint.is_empty() && !c.busy => self.hint,
            None if !self.hint.is_empty() => "Steer it, Ctrl-Q to queue, or Ctrl-C to stop",
            None if c.busy => "Steer it, Ctrl-Q to queue, or Esc to stop",
            None => "Ask for something, or / for commands",
        }
    }

    /// Writes a line into the window.
    fn put(&self, buf: &mut Buffer, y: usize, l: &Line) {
        let area = buf.area;
        let row = Rect::new(area.x, area.y + y as u16, area.width, 1);
        if row.y >= area.bottom() {
            return;
        }
        if let Some(style) = self.theme.ground(l.ground) {
            buf.set_style(row, style);
        }
        self.put_at(buf, 0, y, l);
    }

    fn put_at(&self, buf: &mut Buffer, x: usize, y: usize, l: &Line) {
        let (mut x, y) = (buf.area.x + x as u16, buf.area.y + y as u16);
        for s in &l.spans {
            let left = buf.area.right().saturating_sub(x) as usize;
            if left == 0 {
                break;
            }
            (x, _) = buf.set_stringn(x, y, &s.text, left, self.theme.style(s.look));
        }
    }

    /// The line above the message box. It says so while there is more below what is in view.
    fn rule(&self, width: usize) -> Line {
        let faint = crate::line::FAINT;
        let mut l = Line::default();
        if self.up > 0 {
            l.add("──", faint);
            if self.fresh {
                let look = Look::of(crate::line::Ink::Accent);
                l.add(" ↓ new text below, End shows it ", look);
            } else {
                l.add(
                    format!(" ↓ {} lines below, End goes there ", self.up),
                    QUIET,
                );
            }
        }
        l.add("─".repeat(width.saturating_sub(l.width())), faint);
        l
    }

    fn draw_footer(&self, buf: &mut Buffer, y: usize, width: usize) {
        let left = self.state();
        // What goes on keeps at least a third of the line.
        let right = self.facts(width.saturating_sub(left.width().min(width / 3) + 2));
        let from = width.saturating_sub(right.width());
        self.put_at(buf, from, y, &right);
        if let Some(s) = left.spans.first() {
            let text = fit(&s.text, from.saturating_sub(2));
            self.put(buf, y, &Line::of(text, s.look));
        }
    }
}
