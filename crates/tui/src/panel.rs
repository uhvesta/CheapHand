//! What takes the place of the message box: a list to pick from, or a question.

use std::ops::Range;

use cheaphand_text::{first_line, plural};
use cheaphand_view::{Asked, Choice, Form, Item, Menu, Subject, lang_of, plain_command};

use crate::below::{ACCENT, WARN, within};
use crate::blocks::draw_diff;
use crate::line::{FAINT, Ground, Ink, Line, Look, QUIET, TEXT, fit, flow, width_of, wrap};
use crate::markdown::{asked, within_line};
use crate::screen::{Field, Screen};
use crate::select::{Hit, Target};
use crate::sheet::EDGE;
use crate::table::table;

/// Most rows of a list, and of one with headings, which is long.
const ROWS: usize = 10;
const LONG_ROWS: usize = 16;
/// What stays of the conversation over a list or a question.
const LEAST: usize = 3;
/// Most rows of what is written for an answer.
const WORDS: usize = 5;

/// Lines in place of the message box.
pub(crate) struct Panel {
    pub lines: Vec<Line>,
    pub hits: Vec<Hit>,
    /// The line at its left.
    pub side: Look,
    /// Where something is written in it: the row and the column of the caret.
    pub caret: Option<(usize, usize)>,
    /// Where the message box is in it, for clicks.
    pub field: Option<Field>,
    pub keys: Vec<(&'static str, &'static str)>,
    /// It stands between two lines, and not in the shaded part of the window. What is written in it
    /// has these rows, which are shaded.
    pub framed: Option<Range<usize>>,
}

impl Panel {
    /// Leaves `room` lines of the answers where there are more, with the chosen one among them.
    fn keep(&mut self, chosen: usize, room: usize, width: usize) {
        let n = self.lines.len();
        if n <= room || room == 0 {
            return;
        }
        let of = |h: &&Hit| h.what == Target::Answer(chosen);
        let first = self.hits.iter().find(of).map_or(0, |h| h.row);
        let last = self.hits.iter().rfind(of).map_or(0, |h| h.row);
        let from = (last + 1).saturating_sub(room).min(first);
        self.lines = self.lines.drain(from..from + room).collect();
        mark_more(&mut self.lines, from > 0, from + room < n, width);
        self.hits.retain(|h| (from..from + room).contains(&h.row));
        for h in &mut self.hits {
            h.row -= from;
        }
        self.caret = self.caret.and_then(|(row, col)| {
            let row = row.checked_sub(from).filter(|r| *r < room)?;
            Some((row, col))
        });
        self.field = self.field.take().and_then(|f| {
            let row = f.row.checked_sub(from)?;
            Some(Field { row, ..f })
        });
    }
}

impl Screen {
    /// What stands in place of the message box now, in at most `room` lines, right of the edge that
    /// the box has.
    pub(crate) fn panel(&self, width: usize, room: usize) -> Option<Panel> {
        let width = width - EDGE;
        let most = room.saturating_sub(1);
        let room = room.saturating_sub(LEAST).max(4);
        if let Some(m) = self.chat.menu.as_ref().filter(|m| !m.typed) {
            let about = self.chat.about_chosen();
            return Some(match &m.table {
                Some(t) => table(m, t, about, width, room),
                None => list(m, about, width, room),
            });
        }
        (self.chat.opened_paste().is_none() && self.chat.answers_now())
            .then(|| self.question(width, room, most))
    }

    /// In `room` lines if that will do, and in no more than `most`.
    fn question(&self, width: usize, room: usize, most: usize) -> Panel {
        let c = &self.chat;
        let q = &c.questions[0];
        let inner = width.saturating_sub(3).max(1);
        let mut out = Vec::new();
        let (body, why) = match &q.subject {
            Subject::Permission {
                tool, detail, why, ..
            } => {
                out.push(Line::of(q.title(&c.host), WARN.bold()));
                let body = match detail.split_once("\n@@ ") {
                    Some((path, change)) if matches!(tool.as_str(), "edit" | "write") => {
                        let mut ls = wrap(&plain_command(path), inner, TEXT.bold());
                        draw_diff(
                            &format!("@@ {change}"),
                            lang_of(path.trim_end()),
                            inner,
                            &mut ls,
                        );
                        ls
                    }
                    _ => {
                        let mut ls = wrap(&plain_command(detail), inner, TEXT);
                        for l in &mut ls {
                            l.ground = Ground::Well;
                        }
                        ls
                    }
                };
                (body, why.as_str())
            }
            Subject::Question { text, form, .. } => return self.form(q, text, form, width, room),
        };
        let beside = self.beside(q);
        if let Some(l) = out.first_mut().filter(|_| !beside.is_empty()) {
            l.add(format!("  {beside}"), FAINT);
        }
        if !why.is_empty() {
            out.extend(within(wrap(why, inner, QUIET)).take(3));
        }
        let mut answers = self.answers(width);
        // Every answer has to be in view, and what is approved as well: when the middle doesn't
        // fit, the end shows too.
        let left = room.saturating_sub(out.len() + answers.lines.len() + 1);
        let rows = left.max(3);
        let hidden = if body.len() > rows {
            body.len() + 1 - rows
        } else {
            0
        };
        let head = if hidden > 0 { rows / 2 } else { body.len() };
        for (i, b) in body.into_iter().enumerate() {
            if hidden > 0 && i == head {
                let text = format!("  … {hidden} more lines: Ctrl-O shows them above");
                out.push(Line::of(fit(&text, width), WARN));
            }
            if i < head || i >= head + hidden {
                let ground = b.ground;
                let mut b = b.after("  ", TEXT);
                b.ground = ground;
                out.push(b);
            }
        }
        out.push(Line::default());
        let first = out.len();
        answers.keep(self.chat.answer_at, most.saturating_sub(first), width);
        for h in &mut answers.hits {
            h.row += first;
        }
        if let Some(c) = &mut answers.caret {
            c.0 += first;
        }
        if let Some(f) = &mut answers.field {
            f.row += first;
        }
        out.append(&mut answers.lines);
        Panel {
            lines: out,
            ..answers
        }
    }

    /// For whom something is asked, and how much more is.
    fn beside(&self, q: &Asked) -> String {
        let c = &self.chat;
        let mut out = Vec::new();
        if let Some(task) = q.agent.as_ref().and_then(|id| c.task_of(id)) {
            out.push(format!("for the sub-agent: {}", first_line(task, 40)));
        }
        if c.questions.len() > 1 {
            out.push(format!("and {} more after this", c.questions.len() - 1));
        }
        out.join(", ")
    }

    /// What the model or a server wants to know: what it is about, a tab for each question where
    /// there are several, and the one in view with its choices.
    fn form(&self, q: &Asked, text: &str, form: &Form, width: usize, room: usize) -> Panel {
        let c = &self.chat;
        let inner = width.saturating_sub(1).max(1);
        // Empty lines come only where there is room for them.
        let airy = room >= 14;
        let gap = |out: &mut Vec<Line>| {
            if airy {
                out.push(Line::default());
            }
        };
        let mut p = Panel {
            lines: Vec::new(),
            hits: Vec::new(),
            side: ACCENT,
            caret: None,
            field: None,
            keys: c.answer_keys(),
            framed: Some(0..0),
        };
        let mut title = Line::of(fit(&q.title(&c.host), inner), TEXT.bold());
        let beside = self.beside(q);
        if !beside.is_empty() {
            let left = inner.saturating_sub(title.width() + 2);
            title.add(format!("  {}", fit(&beside, left)), FAINT);
        }

        // What stands under what it is about, which gets the room that this leaves.
        let mut low = Vec::new();
        gap(&mut low);
        let mut tabs = None;
        if form.has_pages() {
            let (lines, hits) = pages(form, inner);
            tabs = Some((low.len(), hits));
            low.extend(lines);
            gap(&mut low);
        }
        let f = form.field();
        if !f.title.is_empty() {
            let colon = if f.title.ends_with(['?', ':', '.', '!']) {
                ""
            } else {
                ":"
            };
            let head = format!("{}{colon}", plain_command(&f.title));
            let mut lines = said(&head, true, inner, TEXT.bold());
            let takes = f.takes();
            if let Some(l) = lines.last_mut()
                && !takes.is_empty()
                && l.width() + width_of(&takes) + 2 < inner
            {
                l.add(format!("  {takes}"), FAINT);
            }
            low.extend(lines);
        }
        low.extend(
            asked(&f.about, inner, QUIET)
                .into_iter()
                .filter(|l| l.width() > 0),
        );

        let all = c.answers();
        let writes = c.amends();
        let field = writes.then(|| self.written(inner.saturating_sub(4).max(1)));
        let bar = field
            .as_ref()
            .map_or(0, |f| f.0.len().clamp(1, WORDS) + if airy { 2 } else { 0 });
        let wrong = wrap(&form.wrong, inner, WARN);
        let wrong: Vec<_> = wrong.into_iter().filter(|l| l.width() > 0).collect();

        // Of many choices those around the chosen one show.
        let mut rows = Vec::new();
        let labels = all.iter().filter(|a| !a.about.is_empty() && !a.is_own());
        let wide = widest(labels, true);
        let mut at = 0..0;
        for (i, a) in all.iter().enumerate() {
            // Where there is nothing to choose, what is written is all there is.
            if a.is_own() && all.len() == 1 {
                break;
            }
            let from = rows.len();
            let mut lines = Vec::new();
            pick(a, i == c.answer_at, writes, wide, inner, &mut lines);
            rows.extend(lines.into_iter().map(|l| (i, l)));
            if i == c.answer_at {
                at = from..rows.len();
            }
        }
        let used = 2 + low.len() + bar + wrong.len();
        let most = room.saturating_sub(used).max(3.min(rows.len()));
        let n = rows.len().min(most);
        let from = at.end.saturating_sub(n).min(rows.len() - n);
        let more = (from > 0, from + n < rows.len());
        let (which, mut shown): (Vec<_>, Vec<_>) = rows.drain(from..from + n).unzip();
        mark_more(&mut shown, more.0, more.1, width);

        p.lines.push(title);
        let left = room.saturating_sub(used - 1 + n).max(1);
        let mut about = asked(text, inner, QUIET);
        if about.len() > left {
            about.truncate(left);
            if let Some(l) = about.last_mut() {
                *l = Line::of(fit(&format!("{} …", l.text()), inner), QUIET);
            }
        }
        p.lines.extend(about.into_iter().filter(|l| l.width() > 0));
        if let Some((row, hits)) = tabs {
            let row = row + p.lines.len();
            p.hits.extend(hits.into_iter().map(|h| h.moved(row, 0)));
        }
        p.lines.append(&mut low);
        for (l, i) in shown.into_iter().zip(which) {
            p.hits
                .push(Hit::new(p.lines.len(), 0..width, Target::Answer(i)));
            p.lines.push(l);
        }
        if let Some(field) = field {
            self.bar(field, airy, width, &mut p);
        }
        p.lines.extend(wrong);
        p
    }

    /// The rows for what is written in answer.
    fn bar(&self, field: (Vec<Line>, usize, usize), airy: bool, width: usize, p: &mut Panel) {
        let (rows, at, x) = field;
        if airy {
            p.lines.push(Line::default());
        }
        let top = p.lines.len();
        let from = (at + 1).saturating_sub(WORDS);
        let all = self.chat.answers();
        let hint = all.get(self.chat.answer_at).map_or("", Choice::asks_for);
        for (k, r) in rows.iter().enumerate().skip(from).take(WORDS) {
            let mut l = Line::of(if k == from { " › " } else { "   " }, ACCENT.bold());
            if self.editor.is_empty() {
                l.add(fit(hint, width.saturating_sub(5)), FAINT);
            }
            l.spans.extend(r.spans.iter().cloned());
            let hit = Hit::new(p.lines.len(), 0..width, Target::Answer(self.chat.answer_at));
            p.hits.push(hit);
            p.lines.push(l);
        }
        p.framed = Some(top..p.lines.len());
        if airy {
            p.lines.push(Line::default());
        }
        p.caret = Some((top + at - from, (3 + x).min(width - 1)));
        p.field = Some(Field {
            row: top,
            first: from,
            width: width.saturating_sub(5).max(1),
            col: 3,
        });
    }

    /// The answers alone, and what is written for the chosen one.
    fn answers(&self, width: usize) -> Panel {
        let c = &self.chat;
        let all = c.answers();
        let mut p = Panel {
            lines: Vec::new(),
            hits: Vec::new(),
            side: WARN,
            caret: None,
            field: None,
            keys: c.answer_keys(),
            framed: None,
        };
        if !self.hint.is_empty() {
            for k in p.keys.iter_mut().filter(|k| **k == ("Esc", "stops")) {
                k.0 = "Ctrl-C";
            }
        }
        let labels = all.iter().filter(|a| !a.about.is_empty());
        // What the model wrote may have marks in it, and a rule is what it says.
        let wide = widest(labels, false);
        for (i, a) in all.iter().enumerate() {
            let first = p.lines.len();
            let on = i == c.answer_at;
            let mark = if on { "› " } else { "  " };
            let key = a.key.map_or("   ".to_owned(), |k| format!("{k}. "));
            let mut l = Line::of(mark, WARN.bold());
            l.add(key, if on { WARN.bold() } else { FAINT });
            let writes = on && c.amends() && a.writes;
            let look = if on { TEXT.bold() } else { TEXT };
            if writes || (a.is_own() && on) {
                self.words(a, l, width, &mut p);
            } else {
                answer(a, look, on, (wide, false), l, width, &mut p.lines);
            }
            for row in first..p.lines.len() {
                if on {
                    p.lines[row].ground = Ground::Chosen;
                }
                p.hits.push(Hit::new(row, 0..width, Target::Answer(i)));
            }
        }
        p
    }

    /// The chosen answer with what is written behind it.
    fn words(&self, a: &Choice, mut l: Line, width: usize, p: &mut Panel) {
        let mut label = plain_command(&a.with_words()).into_owned();
        if let Some(s) = a.scopes.get(a.scope) {
            // The choice of how long it holds has no room beside the words.
            label = format!("{} {s}, ", label.trim_end_matches(", "));
        }
        let start = l.width();
        l.add(label.trim_end(), TEXT.bold());
        if l.width() > start {
            l.add(" ", TEXT);
        }
        let mut col = l.width();
        if col > width / 2 {
            let label = std::mem::take(&mut l);
            let text: String = label
                .spans
                .iter()
                .skip(2)
                .map(|s| s.text.as_str())
                .collect();
            let inner = width.saturating_sub(start + 1).max(8);
            for (k, part) in wrap(text.trim_end(), inner, TEXT.bold())
                .into_iter()
                .enumerate()
            {
                let mut row = if k == 0 {
                    let mut r = Line::default();
                    r.spans.extend(label.spans.iter().take(2).cloned());
                    r
                } else {
                    Line::of(" ".repeat(start), TEXT)
                };
                row.spans.extend(part.spans);
                p.lines.push(row);
            }
            col = start;
            l = Line::of(" ".repeat(start), TEXT);
        }
        let room = width.saturating_sub(col + 1).max(1);
        let (rows, at, x) = self.written(room);
        let from = (at + 1).saturating_sub(WORDS);
        let top = p.lines.len();
        for (k, r) in rows.iter().enumerate().skip(from).take(WORDS) {
            let mut row = if k == from {
                std::mem::take(&mut l)
            } else {
                Line::of(" ".repeat(col), TEXT)
            };
            if self.editor.is_empty() {
                row.add(fit(a.asks_for(), room), FAINT);
            }
            row.spans.extend(r.spans.iter().cloned());
            p.lines.push(row);
        }
        p.caret = Some((top + at - from, (col + x).min(width - 1)));
        p.field = Some(Field {
            row: top,
            first: from,
            width: room,
            col,
        });
    }
}

/// How wide the widest of these labels is.
fn widest<'a>(of: impl Iterator<Item = &'a Choice>, marks: bool) -> usize {
    let lines = of.map(|a| said(&a.label, marks, usize::MAX / 4, TEXT));
    let wide = lines.map(|l| l.first().map_or(0, Line::width));
    wide.max().unwrap_or(0)
}

/// The words of an answer, with the marks in them as what they mean or as they are.
fn said(text: &str, marks: bool, width: usize, look: Look) -> Vec<Line> {
    let text = plain_command(text);
    if marks {
        within_line(&text, width, look)
    } else {
        wrap(&text, width, look)
    }
}

/// The names of several questions, in as many lines as they take, and where each stands.
fn pages(form: &Form, width: usize) -> (Vec<Line>, Vec<Hit>) {
    let mut lines = vec![Line::default()];
    let mut hits = Vec::new();
    for (i, (name, answered)) in form.pages().enumerate() {
        let on = i == form.at;
        let done = if answered { "✓ " } else { "" };
        let room = width.saturating_sub(2 + width_of(done)).max(1);
        let name = fit(&plain_command(name), room.min(24));
        let wide = width_of(&name) + width_of(done) + 2;
        let mut l = lines.pop().unwrap_or_default();
        if l.width() > 0 && l.width() + 1 + wide > width {
            lines.push(std::mem::take(&mut l));
        }
        if l.width() > 0 {
            l.add(" ", TEXT);
        }
        let from = l.width();
        if on {
            let look = Look {
                reverse: true,
                ..ACCENT.bold()
            };
            l.add(format!(" {done}{name} "), look);
        } else {
            l.add(format!(" {done}"), Look::of(Ink::Ok).pill());
            l.add(format!("{name} "), QUIET.pill());
        }
        hits.push(Hit::new(lines.len(), from..l.width(), Target::Page(i)));
        lines.push(l);
    }
    (lines, hits)
}

/// One of the choices of a question: with an arrow where it is the chosen one, and with a tick
/// where it is picked.
fn pick(a: &Choice, on: bool, writes: bool, wide: usize, width: usize, out: &mut Vec<Line>) {
    const DONE: Look = Look::of(Ink::Ok);
    let mut l = Line::default();
    // Where one alone can be picked, the tick stands where the arrow would.
    if a.ticked && !a.several && !on {
        l.add("✓ ", DONE);
    } else {
        l.add(if on { "› " } else { "  " }, ACCENT.bold());
    }
    if a.several {
        l.add(
            if a.ticked { "✓ " } else { "• " },
            if a.ticked { DONE } else { FAINT },
        );
    }
    let look = match (on, a.is_own()) {
        (true, _) => ACCENT.bold(),
        (_, true) => FAINT,
        _ => TEXT,
    };
    if a.is_own() {
        let about = if on && writes {
            "type your answer below"
        } else {
            a.about.as_str()
        };
        l.add(
            fit(
                &format!("{} ({about})", a.label),
                width.saturating_sub(l.width()),
            ),
            look,
        );
        return out.push(l);
    }
    answer(a, look, false, (wide, true), l, width, out);
}

/// One answer as it stands when nothing is written for it.
fn answer(
    a: &Choice,
    look: Look,
    on: bool,
    (wide, marks): (usize, bool),
    first: Line,
    width: usize,
    out: &mut Vec<Line>,
) {
    let start = first.width();
    let inner = width.saturating_sub(start + 1).max(8);
    // What an answer allows has to be read whole.
    let label = said(&a.label, marks, inner, look);
    let one = label.len() == 1;
    let long = label.first().map_or(0, Line::width);
    let mut first = Some(first);
    for part in label {
        let blank = || Line::of(" ".repeat(start), TEXT);
        let mut row = first.take().unwrap_or_else(blank);
        row.spans.extend(part.spans);
        out.push(row);
    }
    let mut behind = Line::default();
    if a.scopes.len() > 1 && on {
        for (n, s) in a.scopes.iter().enumerate() {
            let is = n == a.scope;
            behind.add(if n > 0 { "  " } else { "" }, TEXT);
            behind.add(
                if is {
                    format!("[{s}]")
                } else {
                    format!(" {s} ")
                },
                if is { ACCENT.bold() } else { FAINT },
            );
        }
    } else if let Some(s) = a.scopes.get(a.scope) {
        behind.add(s.as_str(), FAINT);
    } else {
        for l in said(&a.about, marks, usize::MAX / 4, FAINT) {
            behind.spans.extend(l.spans);
        }
    }
    if behind.width() == 0 {
        return;
    }
    let last = out.last_mut().expect("a label has a line");
    // What is offered has its words in a column of their own.
    let gap = if one && !a.about.is_empty() && wide <= width / 2 {
        wide + 2 - long
    } else {
        2
    };
    if last.width() + gap + behind.width() < width {
        last.add(" ".repeat(gap), TEXT);
        last.spans.extend(behind.spans);
    } else if a.scopes.len() > 1 {
        let mut row = Line::of(" ".repeat(start), TEXT);
        row.spans.extend(behind.spans);
        out.push(row);
    } else {
        let about = flow(&behind.spans, inner);
        out.extend(about.into_iter().map(|l| l.after(&" ".repeat(start), TEXT)));
    }
}

/// The chosen line of a list, and how wide its names are.
pub(crate) fn row(item: &Item, on: bool, wide: usize, width: usize) -> Line {
    let mut l = Line::of(if on { "› " } else { "  " }, ACCENT.bold());
    let label = fit(&first_line(&plain_command(&item.label), wide), wide);
    let pad = " ".repeat(wide + 2 - width_of(&label));
    l.add(
        label,
        match (on, item.unread) {
            (true, _) => ACCENT.bold(),
            (_, true) => TEXT.bold(),
            _ => TEXT,
        },
    );
    l.add(pad, TEXT);
    let hint = plain_command(&item.hint).replace('\n', " ");
    // What was changed from how it is by itself stands out.
    let look = if item.group.is_empty() || item.plain {
        FAINT
    } else {
        ACCENT
    };
    l.add(fit(&hint, width.saturating_sub(wide + 6)), look);
    if on {
        l.ground = Ground::Chosen;
    }
    l
}

/// How wide the names in a list are.
pub(crate) fn names(items: &[&Item], width: usize) -> usize {
    let wide = items.iter().map(|i| width_of(&i.label)).max().unwrap_or(0);
    let hints = items.iter().any(|i| !i.hint.is_empty());
    let inner = width.saturating_sub(4).max(1);
    // The settings have long names and short values.
    let grouped = items.iter().any(|i| !i.group.is_empty());
    let half = if grouped { width * 5 / 8 } else { width / 2 };
    let most = if hints { 48.min(half) } else { inner };
    wide.clamp(12, most.max(12))
}

/// Shows at the end of the first and the last row that there are more.
pub(crate) fn mark_more(rows: &mut [Line], before: bool, after: bool, width: usize) {
    let last = rows.len().checked_sub(1);
    let mut put = |at: Option<usize>, sign: &str| {
        let Some(l) = at.and_then(|at| rows.get_mut(at)) else {
            return;
        };
        if l.width() + 2 < width {
            let pad = width - 2 - l.width();
            l.add(" ".repeat(pad), TEXT);
            l.add(sign, QUIET);
        }
    };
    if before {
        put(Some(0), "↑");
    }
    if after {
        put(last, "↓");
    }
}

fn list(m: &Menu, about: Option<&str>, width: usize, room: usize) -> Panel {
    let mut p = Panel {
        lines: Vec::new(),
        hits: Vec::new(),
        side: ACCENT,
        caret: None,
        field: None,
        keys: m.keys(),
        framed: None,
    };
    let items = m.shown();
    let title = fit(&m.title, width.saturating_sub(4));
    let mut l = Line::of(title, TEXT.bold());
    let writes = !m.writes.is_empty();
    let sought = m.sought.as_deref().unwrap_or_default();
    if m.sought.is_some() && !writes {
        l.add("  ", FAINT);
        if sought.is_empty() {
            p.caret = Some((0, l.width()));
            l.add("type to search", FAINT);
        } else {
            l.add(fit(sought, width.saturating_sub(l.width() + 2)), ACCENT);
            p.caret = Some((0, l.width()));
        }
    }
    p.lines.push(l);
    if writes {
        let mut l = Line::of("› ", ACCENT.bold());
        l.add(fit(sought, width.saturating_sub(4)), TEXT);
        p.caret = Some((1, l.width()));
        p.lines.push(l);
    }

    let mut tail = Vec::new();
    let inner = width.saturating_sub(4).max(1);
    if m.any_levels() {
        tail.push(Line::default());
        tail.push(sets(m.chosen(), &mut p.hits, width));
    }
    let mut words = Vec::new();
    for a in about.into_iter().chain(m.about.iter().map(String::as_str)) {
        let text = plain_command(a).replace('\n', "↵");
        words.extend(within(wrap(&text, inner, FAINT)));
    }
    if items.iter().any(|i| !i.about.is_empty()) {
        // The list stays where it is from line to line.
        words.resize(words.len().clamp(2, 3), Line::default());
    }
    if !words.is_empty() && !writes {
        tail.push(Line::default());
    }
    tail.extend(words);

    // The headings are rows as well.
    let wide = names(&items, width);
    let mut rows = Vec::new();
    let mut at = 0;
    let mut group = "";
    for (i, item) in items.iter().enumerate() {
        if item.group != group {
            group = item.group;
            rows.push((None, Line::of(format!("  {group}"), QUIET.bold())));
        }
        if i == m.at {
            at = rows.len();
        }
        rows.push((Some(i), row(item, i == m.at, wide, width)));
    }
    let grouped = items.iter().any(|i| !i.group.is_empty());
    let most = if grouped { LONG_ROWS } else { ROWS };
    // The choices come before the words on them.
    let n = most.min(rows.len()).min(room.saturating_sub(1).max(1));
    tail.truncate(room.saturating_sub(p.lines.len() + n));
    let mut from = (at + 1).saturating_sub(n).min(rows.len() - n);
    if at > 0 && from == at && rows[at - 1].0.is_none() {
        from -= 1;
    }
    if at == 1 && grouped {
        from = 0;
    }
    let more = rows.len() > from + n;
    let first = p.lines.len();
    let mut shown: Vec<_> = rows.drain(from..(from + n).min(rows.len())).collect();
    for (k, (i, _)) in shown.iter().enumerate() {
        if let Some(i) = i {
            let hit = Hit::new(first + k, 0..width, Target::Choice(*i));
            p.hits.push(hit);
        }
    }
    let mut lines: Vec<_> = shown.drain(..).map(|r| r.1).collect();
    mark_more(&mut lines, from > 0, more, width);
    p.lines.extend(lines);
    if items.is_empty() && !writes {
        p.lines
            .push(Line::of(format!("  {}", m.says_empty()), QUIET));
    }
    for h in &mut p.hits {
        if matches!(h.what, Target::Level(_) | Target::Size(_)) {
            h.row = p.lines.len() + 1;
        }
    }
    p.lines.extend(tail);
    if items.len() > n && !grouped {
        let text = plural(items.len(), "line");
        let l = &mut p.lines[0];
        if l.width() + width_of(&text) + 4 < width {
            l.add(" ".repeat(width - l.width() - width_of(&text) - 1), TEXT);
            l.add(text, FAINT);
        }
    }
    p
}

/// What can be set on the chosen line, each with its key.
fn sets(item: Option<&Item>, hits: &mut Vec<Hit>, width: usize) -> Line {
    let mut l = Line::of("  ", TEXT);
    let Some(item) = item.filter(|i| i.levels.len() > 1 || i.sizes.len() > 1) else {
        l.add("Nothing to set on this one", FAINT);
        return l;
    };
    let mut one = |name: &str, all: &[String], at: usize, key: &str, what: fn(usize) -> Target| {
        if all.len() < 2 {
            return;
        }
        if l.width() > 2 {
            l.add("     ", TEXT);
        }
        l.add(format!("{name} "), QUIET);
        for (n, t) in all.iter().enumerate() {
            let from = l.width();
            let is = n == at;
            l.add(
                if is {
                    format!("[{t}]")
                } else {
                    format!(" {t} ")
                },
                if is { ACCENT.bold() } else { FAINT },
            );
            hits.push(Hit::new(0, from..l.width(), what(n)));
        }
        l.add(format!(" {key}"), QUIET);
    };
    one("Effort", &item.levels, item.level, "← →", Target::Level);
    one("Context", &item.sizes, item.size, "Tab", Target::Size);
    if l.width() > width {
        l = l.cut(0, width)[1].clone();
    }
    l
}
