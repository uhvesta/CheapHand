//! The table of sessions: where they are from on top, a column for each thing that tells them
//! apart, and as many lines as there is room for.

use cheaphand_text::{first_line, plural};
use cheaphand_view::{Item, Menu, OURS, SessionTable, Sort, plain_command};

use crate::below::{ACCENT, within};
use crate::line::{FAINT, Ground, Line, QUIET, TEXT, fit, width_of, wrap};
use crate::panel::{Panel, mark_more};
use crate::select::{Hit, Target};

/// How wide the times are, with the space behind them.
const TIME: usize = 13;
/// The narrowest that a name is, before a column goes.
const NAME: usize = 26;

/// How wide each column is; one that has no room is 0.
struct Columns {
    name: usize,
    used: usize,
    created: usize,
    from: usize,
    place: usize,
}

impl Columns {
    fn of(items: &[&Item], width: usize) -> Self {
        let rows = || items.iter().filter_map(|i| i.row.as_deref());
        let widest =
            |f: fn(&cheaphand_view::Row) -> &str| rows().map(|r| width_of(f(r))).max().unwrap_or(0);
        // With nothing but cheaphand's here there is nothing to tell apart.
        let from = match widest(|r| &r.from) {
            0 => 0,
            n => n.clamp(OURS.len(), 14) + 2,
        };
        let place = widest(|r| &r.place).clamp(8, (width / 3).max(12));
        let mut c = Self {
            name: 0,
            used: TIME,
            created: TIME - 3,
            from,
            place,
        };
        // The folder tells more than when a session was begun.
        let free = |c: &Self| width.saturating_sub(4 + c.used + c.created + c.from + c.place);
        if free(&c) < NAME {
            c.created = 0;
        }
        if free(&c) < NAME {
            c.place = c.place.min(16);
        }
        if free(&c) < NAME {
            c.place = 0;
        }
        if free(&c) < NAME / 2 {
            c.from = 0;
        }
        let names = items.iter().map(|i| width_of(&i.label)).max().unwrap_or(0);
        c.name = free(&c).max(8).min(names.max(NAME) + 2);
        // What the names don't need is for the folders.
        if c.place > 0 {
            c.place += free(&c).saturating_sub(c.name);
        }
        c
    }

    fn head(&self, sort: Sort) -> Line {
        let mut l = Line::of("  ", TEXT);
        let mut one = |text: &str, wide: usize, by: bool| {
            if wide > 0 {
                let look = if by { ACCENT.bold() } else { QUIET };
                l.add(fit(text, wide), look);
                l.add(" ".repeat(wide.saturating_sub(width_of(text))), TEXT);
            }
        };
        one("Session", self.name, false);
        // By relevance the last used come first in each folder.
        one("Last updated", self.used, sort != Sort::Created);
        one("Created", self.created, sort == Sort::Created);
        one("From", self.from, false);
        one("Location", self.place, false);
        l
    }

    fn row(&self, item: &Item, on: bool) -> Line {
        let mut l = Line::of(if on { "› " } else { "  " }, ACCENT.bold());
        let label = first_line(&plain_command(&item.label), self.name);
        let Some(r) = item.row.as_deref() else {
            return l;
        };
        let look = match (on, item.unread) {
            (true, _) => ACCENT.bold(),
            (_, true) => TEXT.bold(),
            _ => TEXT,
        };
        let (from, whose) = match r.from.as_str() {
            "" => (OURS, FAINT),
            f => (f, QUIET),
        };
        let busy = if r.used_said == "at work" {
            ACCENT
        } else {
            FAINT
        };
        for (text, wide, look) in [
            (label.as_str(), self.name, look),
            (&r.used_said, self.used, busy),
            (&r.created_said, self.created, FAINT),
            (from, self.from, whose),
            (&r.place, self.place, FAINT),
        ] {
            if wide > 0 {
                let text = fit(&plain_command(text), wide - 1);
                let pad = wide - width_of(&text);
                l.add(text, look);
                l.add(" ".repeat(pad), TEXT);
            }
        }
        if on {
            l.ground = Ground::Chosen;
        }
        l
    }
}

/// The sources, the one that shows marked.
fn sources(t: &SessionTable, hits: &mut Vec<Hit>, row: usize, width: usize) -> Line {
    let mut l = Line::of("  Source: ", QUIET);
    for (n, s) in t.sources.iter().enumerate() {
        let is = n == t.source;
        let text = if is {
            format!("[{s}]")
        } else {
            format!(" {s} ")
        };
        let from = l.width();
        l.add(text, if is { ACCENT.bold() } else { FAINT });
        hits.push(Hit::new(row, from..l.width(), Target::Source(n)));
    }
    if l.width() > width {
        l = l.cut(0, width)[1].clone();
    }
    l
}

pub(crate) fn table(
    m: &Menu,
    t: &SessionTable,
    about: Option<&str>,
    width: usize,
    room: usize,
) -> Panel {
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
    let mut l = Line::of(m.title.as_str(), TEXT.bold());
    l.add("  ", TEXT);
    let sought = m.sought.as_deref().unwrap_or_default();
    p.caret = Some((0, l.width()));
    if sought.is_empty() {
        l.add("type to search names, folders and what was said", FAINT);
    } else {
        l.add(fit(sought, width.saturating_sub(l.width() + 2)), ACCENT);
        p.caret = Some((0, l.width()));
    }
    let count = plural(items.len(), "session");
    if l.width() + width_of(&count) + 4 < width {
        l.add(" ".repeat(width - l.width() - width_of(&count) - 1), TEXT);
        l.add(count, FAINT);
    }
    p.lines.push(l);
    p.lines.push(sources(t, &mut p.hits, 1, width));
    let c = Columns::of(&items, width);
    if room > 8 {
        p.lines.push(Line::default());
    }
    p.lines.push(c.head(t.sort));

    let mut tail = Vec::new();
    if room > 10 {
        let inner = width.saturating_sub(4).max(1);
        let said = m.said().map(|s| format!("Said in it: {s}"));
        let words = said.as_deref().or(about).unwrap_or_default();
        tail.extend(within(wrap(&plain_command(words), inner, FAINT)));
        // The table stays where it is from line to line.
        tail.resize(if width < 100 { 2 } else { 1 }, Line::default());
        tail.insert(0, Line::default());
        if let Some(id) = m.session_id() {
            let mut l = Line::of(format!("  ID {id}"), QUIET);
            if l.width() + 20 < width {
                l.add("  Ctrl-Y copies it", FAINT);
            }
            tail.push(l);
        }
    }
    let n = room
        .saturating_sub(p.lines.len() + tail.len())
        .max(1)
        .min(items.len());
    let from = (m.at + 1).saturating_sub(n).min(items.len() - n);
    let first = p.lines.len();
    let mut rows = Vec::new();
    for (i, item) in items.iter().enumerate().skip(from).take(n) {
        p.hits
            .push(Hit::new(first + i - from, 0..width, Target::Choice(i)));
        rows.push(c.row(item, i == m.at));
    }
    mark_more(&mut rows, from > 0, items.len() > from + n, width);
    p.lines.extend(rows);
    if items.is_empty() {
        p.lines.push(Line::of("  Nothing fits.", QUIET));
    }
    p.lines.extend(tail);
    p
}
