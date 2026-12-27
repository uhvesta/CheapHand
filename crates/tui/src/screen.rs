//! The state behind the window: the chat, where the transcript is scrolled to, what is selected,
//! and the message box.

use cheaphand_text::duration;
use cheaphand_view::{Body, CallState, Chat, Effect, Entry, Shown};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};
use ratatui_core::style::Style;

use crate::below::ACCENT;
use crate::below::WARN;
use crate::blocks::Drawn;
use crate::editor::Editor;
use crate::line::{FAINT, Ground, Line, QUIET, RULE, TEXT, fit, width_of};
use crate::peek::Peek;
use crate::select::low::{Low, Part};
use crate::select::{Folded, Hit, Press, Selection, Tap, Target};
use crate::sheet::{self, EDGE};
use crate::theme::Theme;
use crate::vim::Vim;

/// Most rows of the message box.
const INPUT_ROWS: usize = 8;
/// How many windows full of what was said are there before the user comes to them.
const AHEAD: usize = 8;

pub(crate) struct Screen {
    pub chat: Chat,
    pub editor: Editor,
    pub theme: Theme,
    pub vim: Vim,
    /// What the user's own command says of the session.
    pub status: Option<String>,
    /// How many things wait for the user in the inbox.
    pub waiting: usize,
    /// What a message there is for, of a chat in the tree. From such a one Esc goes back, also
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
    /// The lines under the conversation, and what is selected in them.
    pub low: Low,
    pub pressed: Option<Press>,
    pub hits: Vec<Hit>,
    pub crept: u64,
    pub tapped: Tap,
    /// What the last click folded, from inside it.
    pub folded: Option<Folded>,
    /// What the user opened since the window was scrolled last, the latest at the end.
    pub(crate) opened: Vec<Opened>,
    /// How far from the end the window was when it was drawn last.
    stood: usize,

    pub input: Field,
    /// The keyboard is a Mac's, as far as that can be known.
    pub mac: bool,
    /// The question in view when this was drawn last.
    asked: String,
    /// The last time everything was laid out for another width than before.
    reflowed: bool,
    /// It goes to the begin of the session, as that comes.
    begins: bool,
}

/// Where the message box is: its first row on screen, the first of its rows in view, how wide it is
/// and where it begins.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Field {
    pub row: usize,
    pub first: usize,
    pub width: usize,
    pub col: usize,
}

impl Default for Field {
    fn default() -> Self {
        Self {
            row: 0,
            first: 0,
            width: 1,
            col: 2,
        }
    }
}

/// A line of an entry, by the entry's key, and how many lines the entry had.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Spot {
    key: u64,
    line: usize,
    of: usize,
}

/// Something that was opened, for which the window moves so that as much of it shows as can.
pub(crate) struct Opened {
    key: u64,
    /// How many entries it is, where one line came apart into several.
    n: usize,
    /// How many lines it had when the window moved for it.
    high: usize,
    /// The window may have less room for it once that is drawn.
    again: bool,
    /// The first line in view before it was opened, and whether the window followed its end.
    before: Option<Spot>,
    followed: bool,
}

/// Whether the terminal is one of a Mac, also where this runs elsewhere and iTerm says so.
pub(crate) fn on_a_mac() -> bool {
    let is = |name, value| std::env::var(name).is_ok_and(|v| v == value);
    cfg!(target_os = "macos")
        || is("LC_TERMINAL", "iTerm2")
        || is("TERM_PROGRAM", "Apple_Terminal")
        || is("TERM_PROGRAM", "iTerm.app")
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
            low: Low::default(),
            pressed: None,
            hits: Vec::new(),
            crept: 0,
            tapped: Tap::default(),
            folded: None,
            opened: Vec::new(),
            stood: 0,
            input: Field::default(),
            mac: on_a_mac(),
            asked: String::new(),
            reflowed: false,
            begins: false,
        }
    }

    /// What is left to do for the program around this.
    pub fn effects(&mut self) -> Vec<Effect> {
        if self.chat.menu.as_ref().is_some_and(|m| m.sure) {
            self.chat.choose();
        }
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
        self.mind_modes();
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
        self.mind_modes();
    }

    /// A sub-agent runs no commands of the user's, and an answer may begin with anything.
    fn mind_modes(&mut self) {
        let has = !self.chat.of_agent && !self.chat.answers_now();
        self.editor.take_modes(has);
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
        // It goes up from there, and the window stays as far from the end as it is.
        if self.earlier_came() {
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

    /// Whether what was said before came since the last time, in place of the line of a summary or in
    /// front of all that was here.
    fn earlier_came(&self) -> bool {
        let entries = &self.chat.entries;
        let there = |key| entries.iter().any(|e| e.key == key);
        let ends = self.drawn.last().zip(entries.last());
        ends.is_some_and(|(d, e)| d.key == e.key) && entries.len() > self.drawn.len()
            || self.drawn.iter().any(|d| d.aside && !there(d.key))
    }

    /// Has what is laid out stand with its entries again. What was said before comes in front of them,
    /// or in the middle, and what is there stays as it is.
    fn line_up(&mut self) {
        let entries = &self.chat.entries;
        let (had, now) = (self.drawn.len(), entries.len());
        if had < now {
            let same = |(d, e): &(&Drawn, &Entry)| d.key == e.key;
            let front = self.drawn.iter().zip(entries).take_while(same).count();
            let back = self.drawn[front..].iter().rev();
            let back = back.zip(entries[front..].iter().rev());
            // One that is on another's line has no key, and is as good as any.
            let hidden = |d: &Drawn| d.key == 0;
            let back = back.take_while(|(d, e)| d.key == e.key || hidden(d));
            let back = back.count();
            let new = (front + back..now).map(|_| Drawn::default());
            self.drawn.splice(front..had - back, new);
            if let Some(i) = self.cursor.as_mut().filter(|i| **i >= front) {
                *i += now - had;
            }
        }
        self.drawn.truncate(now);
        self.drawn.resize_with(now, Drawn::default);
    }

    /// Goes to the begin of the session, whether or not that is here yet.
    pub fn go_to_begin(&mut self) {
        self.up = self.total;
        self.chat.go_to_begin();
        self.begins = self.chat.is_part();
    }

    /// Lays out what changed, and keeps what is in view where it is while text is added below it.
    pub fn lay_out(&mut self, width: usize, hold: Option<Spot>) {
        self.reflowed = width != self.width;
        let earlier = self.earlier_came();
        let mut ends = [None; 4];
        if let Some(mut s) = self.selection.take() {
            for (to, n) in ends.iter_mut().zip(s.lines()) {
                *to = self.spot(*n);
            }
            self.selection = Some(s);
        }
        self.line_up();
        let entries = &self.chat.entries;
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
        self.fresh |= self.up > 0 && total > self.total && !self.reflowed && !earlier;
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

    /// Opens an entry, and moves the window so that as much of it shows as can. Or folds one, and
    /// has the window where it was before that was opened, or keeps its first line where it is.
    pub fn fold(&mut self, entry: usize) {
        if !self.chat.entries.get(entry).is_some_and(|e| e.folds()) {
            return;
        }
        self.mind_scrolled();
        let was_open = self.is_open(entry);
        // A sub-agent has a conversation of its own to show.
        if !was_open && self.chat.open_agent(entry) {
            return;
        }
        let (up, fresh) = (self.up, self.fresh);
        let (total, first) = (self.total, self.first_line_of(entry));
        let n = self.chat.sharing(entry, self.whole);
        let key = self.chat.entries[entry].key;
        let new = Opened {
            key,
            n,
            high: 0,
            again: true,
            before: self.spot(total.saturating_sub(up + self.page)),
            followed: up == 0,
        };
        self.chat.fold(entry, self.whole);
        self.selection = None;
        self.lay_out(self.width, None);
        let moved = self.first_line_of(entry);
        self.up = (up + self.total + first).saturating_sub(total + moved);
        self.fresh = fresh;
        if n > 1 || !was_open && self.is_open(entry) {
            self.opened.push(new);
            self.show_opened();
            if let Some(o) = self.opened.last_mut() {
                o.again = true;
            }
            self.stood = self.up;
            return;
        }
        let last = self.opened.pop_if(|o| o.key == key);
        self.opened.retain(|o| o.key != key);
        if let Some(o) = last
            && let Some(top) = o.before.and_then(|b| self.line_of(b))
        {
            let ends = o.followed && self.total.saturating_sub(self.page) <= moved;
            self.up = if ends {
                0
            } else {
                self.total.saturating_sub(top + self.page)
            };
        } else if first < self.top {
            // One that began further up was folded by the line that stood for its first one.
            self.bring(moved, 0);
        }
        self.stood = self.up;
    }

    /// What was opened moves nothing any more once the window was scrolled.
    fn mind_scrolled(&mut self) {
        if self.up != self.stood {
            self.opened.clear();
        }
    }

    /// Scrolls no further than it takes to show the last line of what was opened last, and never
    /// past its first.
    fn show_opened(&mut self) {
        let Some(o) = self.opened.last_mut() else {
            return;
        };
        let again = std::mem::take(&mut o.again);
        let (n, key, was) = (o.n, o.key, o.high);
        let Some(at) = self.chat.entries.iter().position(|e| e.key == key) else {
            return;
        };
        let all = &self.drawn[at..(at + n).min(self.drawn.len())];
        let gap = all.last().map_or(0, |d| d.gap);
        let high = all.iter().map(|d| d.lines.len() + d.gap).sum::<usize>() - gap;
        if high == was && !again {
            return;
        }
        let first = self.first_line_of(at);
        let end = first + high;
        let top = self.total.saturating_sub(self.up + self.page);
        if end > top + self.page || first < top {
            let least = if first < top { first } else { end - self.page };
            self.up = self.total.saturating_sub(least.min(first) + self.page);
        }
        if let Some(o) = self.opened.last_mut() {
            o.high = high;
        }
    }

    /// The lines of what was opened that are in view, by the keys.
    fn opened_in_view(&self) -> Vec<u64> {
        let keys = self.opened.iter().map(|o| o.key);
        let line = |key| {
            let at = self.drawn.iter().position(|d| d.key == key)?;
            Some(self.first_line_of(at))
        };
        keys.filter(|k| line(*k).is_some_and(|l| l >= self.top))
            .collect()
    }

    /// The window follows its end only as long as what was opened stays in view.
    fn stay_with(&mut self, keys: &[u64]) {
        let at = |e: &Entry| keys.contains(&e.key);
        let first = self.chat.entries.iter().position(at);
        let first = first.map(|at| self.first_line_of(at));
        if let Some(first) = first.filter(|f| self.up == 0 && f + self.page < self.total) {
            self.up = self.total - first - self.page;
            self.fresh = true;
        }
    }

    /// Goes to the end, and follows it.
    pub fn go_to_end(&mut self) {
        self.opened.clear();
        self.up = 0;
    }

    /// The entry that is open and begins above what is in view, and goes on in it.
    fn within(&self) -> Option<usize> {
        let (i, line) = self.entry_at(self.top)?;
        let folds = self.chat.entries.get(i).is_some_and(|e| e.folds());
        (line > 0 && folds && self.is_open(i)).then_some(i)
    }

    /// Folds what Escape closes, if there is something of that in view.
    pub fn close_opened(&mut self) -> bool {
        let end = (self.top + self.page).min(self.total).saturating_sub(1);
        // An empty line is between two entries, and the one after it is the next one's.
        let at = |n: usize| (n..=end).find_map(|n| self.entry_at(n)).map(|e| e.0);
        let Some(first) = at(self.top) else {
            return false;
        };
        let last = (self.top..=end).rev().find_map(|n| self.entry_at(n));
        let last = last.map_or(first, |e| e.0);
        let Some((_, at)) = self.chat.to_fold(first..last + 1, self.within()) else {
            return false;
        };
        self.fold(at);
        true
    }

    /// Whether all of an entry shows.
    pub fn is_open(&self, entry: usize) -> bool {
        self.chat.shown(entry, self.whole) == Shown::All
    }

    pub fn show_all(&mut self) {
        self.opened.clear();
        self.whole = !self.whole;
        self.chat.unfold_all();
    }

    pub fn scroll(&mut self, lines: usize, back: bool) {
        if back {
            // What a summary stands for is there before its line is reached.
            let seen = self.top.saturating_sub(3 * self.page);
            let seen = seen..(self.top + self.page).min(self.total);
            let seen: Vec<_> = seen.filter_map(|n| self.entry_at(n)).map(|e| e.0).collect();
            if let (Some(first), Some(last)) = (seen.first(), seen.last()) {
                self.chat.scrolls_up(*first..last + 1);
            }
        }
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
            return self.go_to_end();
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
        if width < 10 || height < 4 {
            self.chat.shows_question(false);
            self.put(buf, 0, &Line::of("Too small", QUIET));
            return None;
        }
        // A question is news: it is shown wherever the window was scrolled to.
        let asked = self.chat.questions.first().map_or("", |q| &q.id);
        if asked != self.asked {
            self.asked = asked.to_owned();
            if !asked.is_empty() {
                self.go_to_end();
            }
        }
        // The sheet has the half of a line over and under its text. A low window has no room for that.
        let edge = usize::from(height >= 20);
        let panel = self.panel(width, height - 2 - 3 * edge);
        let field = Field {
            width: width - 3,
            ..Field::default()
        };
        let (rows, caret_row, caret_col) = self.written(field.width);
        let shown = rows.len().clamp(1, INPUT_ROWS.min(height / 3).max(1));
        // The row with the caret stays in view, and what is in view stays where that lets it.
        let most = rows.len() - shown.min(rows.len());
        let least = (caret_row + 1).saturating_sub(shown);
        let first = self
            .input
            .first
            .clamp(least, caret_row.max(least))
            .min(most);
        let above = match &panel {
            Some(_) => Vec::new(),
            None => self.above(width, height - shown - 3 * edge - 3),
        };
        // A question stands between two lines, with its keys over the last. In a low window that
        // one is left out, and they are the last.
        let framed = panel.as_ref().is_some_and(|p| p.framed.is_some());
        let (over, under) = if framed { (1, 2 * edge) } else { (edge, edge) };
        let box_rows = panel.as_ref().map_or(shown, |p| p.lines.len()) + over + under;
        // What stands over the box to be picked or read takes the place of the line over it, unless
        // that says that there is more to see.
        let covers = panel.is_none() && self.covers();
        let head = usize::from(!(covers || framed) || self.up > 0);
        // It stands apart from the conversation.
        let gap = edge * head;
        self.creep();
        // Until something else is done, the window stays at what is the first by now.
        self.begins &= self.up + self.page >= self.total;
        let hold = self.hold().filter(|_| !self.begins);
        self.page = height - 1 - gap - head - box_rows.min(height - 2 - gap - head) - above.len();
        self.mind_scrolled();
        let opened = self.opened_in_view();
        self.lay_out(width, hold);
        self.show_opened();
        self.stay_with(&opened);
        self.go_there();
        if self.begins {
            self.up = self.total;
            self.begins = self.chat.is_part();
        }
        self.up = self.up.min(self.total.saturating_sub(self.page));
        if self.up == 0 {
            self.fresh = false;
        }
        self.stood = self.up;
        let end = self.total - self.up;
        self.top = end.saturating_sub(self.page);
        self.stretch();
        if self.top < AHEAD * self.page && self.chat.lacks_earlier() {
            self.chat.nears_begin();
        }

        self.low.begin();
        self.draw_transcript(buf, end);
        self.draw_waiting(buf, end);
        let mut y = self.page + gap;
        // The rows of what stands there are known only now.
        for h in &mut self.hits {
            h.row += y + head;
        }
        if head > 0 {
            let over = match self.chat.flashed() {
                // It leaves alone what is selected in the bottom line.
                Some(t) if self.low.holds(Part::Foot) => {
                    Line::of(fit(t, width - EDGE), ACCENT).after("  ", TEXT)
                }
                _ => self.over(width),
            };
            let over = self.low.draws(Part::Over, 0, (0, y), over);
            self.put(buf, y, &over);
            if self.up > 0 {
                self.hits.push(Hit::new(y, 0..width, Target::Down));
            }
            y += 1;
        }
        self.draw_head(buf);
        for (i, l) in above.into_iter().enumerate() {
            let l = self.low.draws(Part::Above, i, (0, y), l);
            self.put(buf, y, &l);
            y += 1;
        }
        let side = panel.as_ref().map_or_else(|| self.mode_look(), |p| p.side);
        let sheet = Rect::new(
            buf.area.x,
            buf.area.y + y as u16,
            buf.area.width,
            (height - 1 - y) as u16,
        );
        if framed {
            self.frame(buf, y, height - 1, edge > 0);
        } else {
            sheet::draw(buf, sheet, &self.theme, side, edge > 0);
        }
        y += over;
        // The first row under what stands in it.
        let end = height - 1 - under;
        let first_answer = panel.as_ref().and_then(|p| {
            let answers = |h: &&Hit| matches!(h.what, Target::Answer(_));
            p.hits.iter().find(answers).map(|h| h.row)
        });
        let caret = if let Some(p) = panel {
            for (i, l) in p.lines.iter().take(end - y).enumerate() {
                if !framed {
                    let row = sheet.y + (edge + i) as u16;
                    sheet::behind(buf, sheet, row, &self.theme, l.ground);
                }
                let l = self.low.draws(Part::Panel, i, (EDGE, y + i), l.clone());
                self.put_at(buf, EDGE, y + i, &l);
            }
            if let Some(bar) = p.framed.filter(|b| !b.is_empty() && y + b.end <= end) {
                let area = Rect::new(EDGE as u16, 0, (width - EDGE - 1) as u16, 0);
                sheet::shade(buf, area, y + bar.start..y + bar.end, &self.theme, edge > 0);
            }
            let hits = p.hits.into_iter().map(|h| h.moved(y, EDGE));
            self.hits.extend(hits.filter(|h| h.row < end));
            // It shows once its first answer does, which stands under what is asked.
            let asks = first_answer.is_some_and(|row| y + row < end);
            self.chat.shows_question(asks);
            let cramped = first_answer.is_some() && !asks;
            self.input = p.field.map_or(field, |f| Field {
                row: f.row + y,
                col: f.col + EDGE,
                ..f
            });
            let hint = if cramped {
                Line::of(fit("  Too small to show the question", width), WARN)
            } else {
                self.hint(&p.keys, width)
            };
            let row = height - 1 - edge * usize::from(framed);
            let hint = self.low.draws(Part::Foot, 0, (0, row), hint);
            self.put(buf, row, &hint);
            p.caret.map(|(row, col)| (y + row, col + EDGE))
        } else {
            self.chat.shows_question(false);
            self.input = Field {
                row: y,
                first,
                ..field
            };
            self.draw_box(buf, y, first, &rows[first..first + shown]);
            let under = self.under(width, head > 0 && self.low.holds(Part::Foot));
            let under = self.low.draws(Part::Foot, 0, (0, height - 1), under);
            self.put(buf, height - 1, &under);
            Some((y + caret_row - first, EDGE + caret_col))
        };
        self.low.done();
        self.chat.sees(self.up == 0);
        caret.map(|(row, col)| Position {
            x: col.min(width - 1) as u16,
            y: row.min(height - 1) as u16,
        })
    }

    /// What is in the message box, laid out, and where the caret is in it.
    pub(crate) fn written(&self, width: usize) -> (Vec<Line>, usize, usize) {
        let pills = self.chat.pastes().spans(self.editor.text());
        let pills: Vec<_> = pills.into_iter().map(|p| p.0).collect();
        self.editor.view(width, &pills)
    }

    /// The keys of a list or a question, after what there is to say right now.
    fn hint(&self, keys: &[(&'static str, &'static str)], width: usize) -> Line {
        let said = self.chat.flashed();
        let mut keys = keys.to_vec();
        loop {
            let mut l = match said {
                Some(t) => Line::of(fit(t, width - EDGE), ACCENT).after("  ", TEXT),
                None => Line::of(" ".repeat(EDGE), TEXT),
            };
            for (i, (key, does)) in keys.iter().enumerate() {
                let first = i == 0 && said.is_none();
                l.add(if first { "" } else { " · " }, QUIET);
                l.add(*key, QUIET.bold());
                l.add(format!(" {does}"), QUIET);
            }
            if l.width() <= width || keys.is_empty() {
                return l;
            }
            // The way out is told, whatever else there is no room for.
            let other = keys.iter().rposition(|k| !matches!(k.0, "Esc" | "Ctrl-C"));
            keys.remove(other.unwrap_or(keys.len() - 1));
        }
    }

    fn draw_transcript(&self, buf: &mut Buffer, end: usize) {
        let under = self.cursor.map(|i| self.first_line_of(i));
        let news = self.chat.news();
        let news = news.and_then(|k| self.chat.entries.iter().position(|e| e.key == k));
        let news = news.and_then(|i| self.first_line_of(i).checked_sub(1));
        // One line more at both ends tells what stands beside an empty one there.
        let lines = self.lines(self.top.saturating_sub(1), end + 1);
        let before = usize::from(self.top > 0);
        let said = |i: Option<usize>| {
            let l = i.and_then(|i| lines.get(i)).and_then(|l| l.1);
            l.is_some_and(|l| l.ground == Ground::Said)
        };
        for (i, (n, line)) in lines.iter().enumerate().skip(before) {
            let (y, n) = (i - before, *n);
            if n >= end {
                break;
            }
            if line.is_none() && news != Some(n) {
                match (said(i.checked_sub(1)), said(Some(i + 1))) {
                    (true, false) => self.half(buf, y, "▀"),
                    (false, true) => self.half(buf, y, "▄"),
                    _ => {}
                }
            }
            if line.is_none() && news == Some(n) {
                let mut l = Line::of("──", RULE);
                l.add(" new ", QUIET);
                l.add("─".repeat(self.width.saturating_sub(l.width() + 1)), RULE);
                self.put(buf, y, &l);
            }
            let Some(l) = *line else { continue };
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

    /// How long the model's question waits by now, at the right of its line.
    fn draw_waiting(&self, buf: &mut Buffer, end: usize) {
        let Some(q) = self.chat.questions.iter().find(|q| q.agent.is_none()) else {
            return;
        };
        let asks = |e: &Entry| {
            e.call()
                .is_some_and(|c| c.id == q.id && c.state == CallState::Running)
        };
        let Some(i) = self.chat.entries.iter().rposition(asks) else {
            return;
        };
        let n = self.first_line_of(i);
        let waits = self.chat.now.saturating_sub(q.since) / 1000 * 1000;
        if waits == 0 || !(self.top..end).contains(&n) {
            return;
        }
        let text = duration(waits).replace(".0s", "s");
        let col = self.width.saturating_sub(width_of(&text) + 1);
        if self.line(n).is_some_and(|l| l.width() + 1 < col) {
            self.put_at(buf, col, n - self.top, &Line::of(text, FAINT));
        }
    }

    /// The first line of what is open stays at the top while the rest of it is read, so that it can
    /// be closed from anywhere in it.
    fn draw_head(&mut self, buf: &mut Buffer) {
        let Some(i) = self.within().filter(|_| self.page > 2) else {
            return;
        };
        let Some(head) = self.drawn[i].lines.first() else {
            return;
        };
        let how = if self.chat.user_opened(i) && self.chat.escape_folds() {
            "Esc closes"
        } else {
            "click closes"
        };
        let room = self.width.saturating_sub(how.len() + 3);
        let [_, mut l, _] = head.cut(0, room);
        l.add(
            " ".repeat(self.width.saturating_sub(l.width() + how.len() + 1)),
            QUIET,
        );
        l.add(how, QUIET);
        l.add(" ", QUIET);
        l.ground = Ground::Chosen;
        buf.set_style(
            Rect::new(buf.area.x, buf.area.y, buf.area.width, 1),
            Style::reset(),
        );
        self.put(buf, 0, &l);
        let hit = Hit::new(0, 0..self.width, Target::Head(i));
        self.hits.push(hit);
    }

    /// What is in the message box.
    fn draw_box(&mut self, buf: &mut Buffer, y: usize, first: usize, rows: &[Line]) {
        for (i, r) in rows.iter().enumerate() {
            let mut l = Line::default();
            // In a chat about something it says what a message there is for.
            if self.editor.is_empty() && !self.chat.busy && self.chat.questions.is_empty() {
                l.add(self.hint, QUIET);
            }
            if let Some(shell) = self.chat.shell().filter(|_| self.editor.is_blank()) {
                l.add(
                    fit(shell.hint(), self.width.saturating_sub(EDGE + 1)),
                    QUIET,
                );
            }
            let r = if self.editor.is_blank() {
                r.clone()
            } else {
                let at = (EDGE, y + i);
                self.low.draws(Part::Box, first + i, at, r.clone())
            };
            for s in r.spans {
                l.add(s.text, s.look);
            }
            if i + 1 == rows.len() && self.chat.menu.as_ref().is_none_or(|m| m.typed) {
                // What a command takes that was just written out.
                l.add(self.chat.takes(), QUIET);
            }
            self.put_at(buf, EDGE, y + i, &l);
        }
    }

    /// The half of a line over or under a message.
    fn half(&self, buf: &mut Buffer, y: usize, half: &str) {
        let Some(style) = self.theme.half(Ground::Said) else {
            return;
        };
        let area = buf.area;
        for x in area.left()..area.right() {
            buf[(x, area.y + y as u16)]
                .set_symbol(half)
                .set_style(style);
        }
    }

    /// The lines over and under a question, of which the second is on row `last`.
    fn frame(&self, buf: &mut Buffer, first: usize, last: usize, both: bool) {
        let rule = Line::of("─".repeat(self.width), FAINT);
        for y in first..=last {
            self.put(buf, y, &Line::default());
        }
        self.put(buf, first, &rule);
        if both {
            self.put(buf, last, &rule);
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
            let mut look = s.look;
            // Without colors nothing else tells the user's own words from the model's.
            look.bold |= l.ground == Ground::Said && self.theme.is_plain();
            (x, _) = buf.set_stringn(x, y, &s.text, left, self.theme.style(look));
        }
    }
}
