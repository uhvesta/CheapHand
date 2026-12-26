//! What a shell writes, as lines of text in their colors.

use gpui::{FontStyle, FontWeight, HighlightStyle, Hsla, UnderlineStyle, px, rgb};

use crate::look::Look;

/// Lines that are kept once they are off the top.
const BACK: usize = 5_000;
/// Rows beyond those that show that are laid out anew with them. The others keep until somebody
/// scrolls there.
const FEW: usize = 100;

/// A shell of the person's own.
pub struct Terminal {
    pub id: u64,
    pub session: String,
    /// The machine that it runs on.
    pub host: String,
    pub name: String,
    pub screen: Screen,
    /// What the server calls it, once it is there, and whether it is over.
    pub shell: String,
    pub over: bool,
}

pub struct Screen {
    now: vt100::Parser,
    used: bool,
    /// What went off the top and wasn't laid out anew since the screen got another size, the latest
    /// last.
    above: Vec<Above>,
    /// The last bytes that were written, in which something may have begun.
    ends: Vec<u8>,
}

/// The first `rows` rows of a screen as it was, up to the end of a line.
struct Above {
    was: vt100::Parser,
    rows: usize,
}

/// How a program wants keys to come.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ways {
    /// Arrow keys as full-screen programs ask for them.
    pub arrows: bool,
    /// What is pasted between two marks.
    pub paste: bool,
}

pub struct Row {
    pub text: String,
    pub looks: Vec<(std::ops::Range<usize>, HighlightStyle)>,
}

fn some(n: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(n).unwrap_or(std::num::NonZeroU16::MIN)
}

/// The look of a letter.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Ink {
    text: vt100::Color,
    ground: vt100::Color,
    /// Bold, dim, italic, underlined and inverse.
    ways: [bool; 5],
}

impl Ink {
    fn of(c: &vt100::Cell) -> Self {
        Self {
            text: c.fgcolor(),
            ground: c.bgcolor(),
            ways: [c.bold(), c.dim(), c.italic(), c.underline(), c.inverse()],
        }
    }

    /// What gives letters this look.
    fn write(self, out: &mut String) {
        out.push_str("\x1b[0");
        for (is, n) in self.ways.into_iter().zip([1, 2, 3, 4, 7]) {
            if is {
                out.push_str(&format!(";{n}"));
            }
        }
        for (color, n) in [(self.text, 38), (self.ground, 48)] {
            match color {
                vt100::Color::Default => {}
                vt100::Color::Idx(i) => out.push_str(&format!(";{n};5;{i}")),
                vt100::Color::Rgb(r, g, b) => out.push_str(&format!(";{n};2;{r};{g};{b}")),
            }
        }
        out.push('m');
    }
}

/// A place in a line: how many bytes stand there, whether a wide letter begins, and its look. The
/// second half of a wide letter has a place, and nothing to write.
struct Place(usize, bool, Ink);

/// A line as it was written, however many rows it took.
#[derive(Default)]
struct Line {
    text: String,
    places: Vec<Place>,
}

impl Line {
    fn push(&mut self, text: &str, wide: bool, ink: Ink) {
        self.text.push_str(text);
        self.places.push(Place(text.len(), wide, ink));
    }

    /// Takes away the blanks at its end, back to the place `from`.
    fn trim(&mut self, from: usize) {
        while self.places.len() > from
            && self.text.ends_with(' ')
            && self
                .places
                .last()
                .is_some_and(|p| p.0 == 1 && p.2 == Ink::default())
        {
            self.text.pop();
            self.places.pop();
        }
    }

    /// The row and the column in which the place `at` is, where a row has `wide` of them.
    fn find(&self, at: usize, wide: usize) -> (usize, usize) {
        let (mut row, mut column) = (0, 0);
        for i in 0..=at {
            // A wide letter goes on to the next row whole.
            let takes = if self.places.get(i).is_some_and(|p| p.1) {
                2
            } else {
                1
            };
            if column > 0 && column + takes > wide {
                (row, column) = (row + 1, 0);
            }
            if i < at {
                column += 1;
            }
        }
        (row, column)
    }

    /// How many rows it takes.
    fn rows(&self, wide: usize) -> usize {
        self.find(self.places.len().saturating_sub(1), wide).0 + 1
    }

    fn write(&self, out: &mut String) {
        let (mut now, mut from) = (Ink::default(), 0);
        for Place(long, _, ink) in &self.places {
            if now != *ink && *long > 0 {
                ink.write(out);
                now = *ink;
            }
            out.push_str(&self.text[from..from + long]);
            from += long;
        }
        if now != Ink::default() {
            out.push_str("\x1b[m");
        }
    }
}

/// The rows of a screen from the first one that was kept.
struct Rows<'a> {
    s: &'a mut vt100::Screen,
    back: usize,
    high: usize,
    wide: u16,
}

impl<'a> Rows<'a> {
    fn of(s: &'a mut vt100::Screen) -> Self {
        let (high, wide) = s.size();
        Self {
            back: s.scrollback_len(),
            high: high.get().into(),
            wide: wide.get(),
            s,
        }
    }

    fn cell(&mut self, row: usize, column: u16) -> Option<&vt100::Cell> {
        let row = self.show(row);
        self.s.cell(row, column)
    }

    /// Scrolls so that a row shows, with as many before it as there is room for, and says where.
    fn show(&mut self, row: usize) -> u16 {
        let top = self.back - self.s.scrollback();
        if (top..top + self.high).contains(&row) {
            return (row - top) as u16;
        }
        let top = (row + 1).saturating_sub(self.high).min(self.back);
        self.s.set_scrollback(self.back - top);
        (row - top) as u16
    }

    /// Whether the line of this row goes on in the next one.
    fn goes_on(&mut self, row: usize) -> bool {
        if row + 1 >= self.back + self.high {
            return false;
        }
        let at = self.show(row);
        self.s.row_wrapped(at) || self.has_gap(row)
    }

    /// Whether a row has an empty place at its end since the wide letter after that had no room.
    fn has_gap(&mut self, row: usize) -> bool {
        let there = |c: &vt100::Cell| c.has_contents() || c.is_wide_continuation();
        let last = self.wide - 1;
        last > 0
            && !self.cell(row, last).is_some_and(there)
            && self.cell(row, last - 1).is_some_and(there)
            && self.cell(row + 1, 0).is_some_and(vt100::Cell::is_wide)
    }

    /// Where the line begins that ends before the row `end`.
    fn line_before(&mut self, end: usize) -> usize {
        let mut from = end - 1;
        while from > 0 && self.goes_on(from - 1) {
            from -= 1;
        }
        from
    }

    fn read(&mut self, rows: std::ops::Range<usize>) -> Line {
        let mut l = Line::default();
        for row in rows {
            let from = l.places.len();
            let goes_on = self.goes_on(row);
            let gap = goes_on && self.has_gap(row);
            let at = self.show(row);
            for c in 0..self.wide - u16::from(gap) {
                let Some(cell) = self.s.cell(at, c) else {
                    break;
                };
                let text = match cell.contents() {
                    "" if !cell.is_wide_continuation() => " ",
                    t => t,
                };
                l.push(text, cell.is_wide(), Ink::of(cell));
            }
            if !goes_on {
                l.trim(from);
            }
        }
        l
    }
}

impl Screen {
    pub fn new(columns: u16, rows: u16) -> Self {
        Self {
            now: vt100::Parser::new(some(rows), some(columns), BACK),
            used: false,
            above: Vec::new(),
            ends: Vec::new(),
        }
    }

    pub fn write(&mut self, bytes: &[u8]) {
        self.used = true;
        self.now.process(bytes);
        // These also clear what is off the top, and some of that isn't on this screen.
        let all = [&self.ends, bytes].concat();
        let has = |what: &[u8]| all.windows(what.len()).any(|w| w == what);
        if !self.above.is_empty() && (has(b"\x1b[3J") || has(b"\x1bc")) {
            self.above.clear();
        }
        self.ends = all[all.len().saturating_sub(3)..].to_vec();
    }

    /// Whether anything was ever written.
    pub const fn used(&self) -> bool {
        self.used
    }

    pub fn columns_and_rows(&self) -> (u16, u16) {
        let (rows, columns) = self.now.screen().size();
        (columns.get(), rows.get())
    }

    /// Goes back through what went off the top, by lines, or with less than 0 forward again.
    pub fn scroll(&mut self, lines: isize) {
        let to = self.scrolled().saturating_add_signed(lines);
        self.reach(to);
        self.now.screen_mut().set_scrollback(to);
    }

    pub fn scrolled(&self) -> usize {
        self.now.screen().scrollback()
    }

    pub fn ways(&self) -> Ways {
        let s = self.now.screen();
        Ways {
            arrows: s.application_cursor(),
            paste: s.bracketed_paste(),
        }
    }

    pub fn text(&self) -> String {
        self.now.screen().contents()
    }

    /// The text between two places, each a line and a column, whichever comes first.
    pub fn between(&self, a: (u16, u16), b: (u16, u16)) -> String {
        let (from, to) = if a <= b { (a, b) } else { (b, a) };
        let s = self.now.screen();
        s.contents_between(from.0, from.1, to.0, to.1)
    }

    /// Gives it another size. Lines that are too long for it go on in the next row, and come
    /// together again once there is room.
    pub fn resize(&mut self, columns: u16, rows: u16) {
        let s = self.now.screen();
        let (high, wide) = s.size();
        // A program that has all of the screen draws it again itself.
        if s.alternate_screen() || wide.get() == columns {
            self.reach(rows.saturating_sub(high.get()).into());
            return self.now.set_size(some(rows), some(columns));
        }
        self.lay_out(columns, rows, s.scrollback());
    }

    /// Has at least so many rows off the top laid out, if there are that many.
    fn reach(&mut self, rows: usize) {
        let there = self.now.screen().scrollback_len();
        if self.above.is_empty() || there >= rows || self.now.screen().alternate_screen() {
            return;
        }
        let (columns, high) = self.columns_and_rows();
        // Whoever scrolls goes on scrolling.
        let rows = rows.max(there * 4).clamp(FEW * 4, BACK);
        self.lay_out(columns, high, rows);
    }

    /// Writes the lines anew that show and those of about `more` rows above them. The others stay as
    /// they are until they are wanted.
    fn lay_out(&mut self, columns: u16, rows: u16, more: usize) {
        let wide = usize::from(columns);
        let want = more + usize::from(rows);
        let s = self.now.screen();
        let off = s.scrollback();
        let (row, column) = s.cursor_position();
        let mut all = Rows::of(self.now.screen_mut());
        let (back, total) = (all.back, all.back + all.high);
        let at = back + usize::from(row);

        // The lines, the last one first. Where the cursor is: in which of them, and at which place.
        // And the first line on the screen.
        let mut lines: Vec<Line> = Vec::new();
        let (mut cursor, mut top) = ((0, 0), 0);
        let (mut left, mut takes) = (total, 0);
        // A few more or less go along, or there would be a rest of each size.
        let few = total <= want + FEW;
        while left > 0 && (few || takes < want || left > back.min(at)) {
            let from = all.line_before(left);
            let line = all.read(from..left);
            if (from..left).contains(&at) {
                let before = all.read(from..at).places.len();
                cursor = (lines.len(), before + usize::from(column));
            }
            if (from..left).contains(&back) {
                top = lines.len();
            }
            // Nothing below the cursor is no line yet.
            if takes > 0 || !line.places.is_empty() || from <= at {
                takes += line.rows(wide);
            }
            lines.push(line);
            left = from;
        }
        while takes < want
            && left == 0
            && let Some(a) = self.above.last_mut()
        {
            let mut all = Rows::of(a.was.screen_mut());
            while takes < want && a.rows > 0 {
                let from = all.line_before(a.rows);
                let line = all.read(from..a.rows);
                takes += line.rows(wide);
                lines.push(line);
                a.rows = from;
            }
            if a.rows == 0 {
                self.above.pop();
            }
        }
        lines.reverse();
        let end = lines.len() - 1;
        (cursor.0, top) = (end - cursor.0, end - top);
        let last = { lines.iter() }
            .rposition(|l| !l.places.is_empty())
            .unwrap_or(0);
        lines.truncate(last.max(cursor.0) + 1);

        let mut out = String::new();
        // How many rows are below the cursor in the end, and how many there are on the screen.
        let (mut below, mut used) = (0, 0);
        let to = lines[cursor.0].find(cursor.1, wide);
        for (i, l) in lines.iter().enumerate() {
            if i > 0 {
                out.push_str("\r\n");
            }
            l.write(&mut out);
            // One that ends just before a wide letter would seem to go on with it.
            let starts_wide = |l: &Line| l.places.first().is_some_and(|p| p.1);
            if lines.get(i + 1).is_some_and(starts_wide)
                && l.find(l.places.len(), wide).1 + 1 == wide
            {
                out.push(' ');
            }
            let takes = l.rows(wide);
            if i == cursor.0 {
                below = takes as isize - 1 - to.0 as isize;
            } else if i > cursor.0 {
                below += takes as isize;
            }
            if i >= top {
                let long = if i == cursor.0 { to.0 + 1 } else { 0 };
                used += takes.max(long);
            }
        }
        // After the screen was cleared nothing of before comes back to it.
        let empty = total.saturating_sub(at + 1);
        let room = if (back > 0 || !self.above.is_empty()) && last <= cursor.0 {
            empty.min(usize::from(rows).saturating_sub(used))
        } else {
            0
        };
        out.push_str(&"\n".repeat(room));
        below += room as isize;
        out.push_str(&match below {
            0 => String::new(),
            n @ 1.. => format!("\x1b[{n}A"),
            n => "\n".repeat(-n as usize),
        });
        out.push_str(&format!("\x1b[{}G", to.1 + 1));
        let s = self.now.screen();
        out.push_str(&s.attributes_formatted());
        out.push_str(&s.input_mode_formatted());
        if s.hide_cursor() {
            out.push_str("\x1b[?25l");
        }
        let mut new = vt100::Parser::new(some(rows), some(columns), BACK);
        new.process(out.as_bytes());
        new.screen_mut().set_scrollback(off);
        // The parser stays, since it may be in the middle of a sequence.
        std::mem::swap(self.now.screen_mut(), new.screen_mut());
        if left > 0 {
            self.above.push(Above {
                was: new,
                rows: left,
            });
        }
        self.drop_old();
    }

    /// Lets go of what is further back than anybody can scroll.
    fn drop_old(&mut self) {
        let mut rows = self.now.screen().scrollback_len();
        let kept = self.above.iter().rev().take_while(|a| {
            let near = rows < BACK;
            rows += a.rows;
            near
        });
        let kept = kept.count();
        self.above.drain(..self.above.len() - kept);
    }

    /// The lines, with what is between two places marked.
    pub fn rows(&self, l: &Look, cursor: bool, marked: Option<[(u16, u16); 2]>) -> Vec<Row> {
        let marked = marked.map(|[a, b]| if a <= b { a..b } else { b..a });
        let s = self.now.screen();
        let (rows, columns) = s.size();
        let at = (cursor && !s.hide_cursor() && s.scrollback() == 0).then(|| s.cursor_position());
        let row = |r: u16| {
            let mut row = Row {
                text: String::new(),
                looks: Vec::new(),
            };
            for c in 0..columns.get() {
                let Some(cell) = s.cell(r, c).filter(|c| !c.is_wide_continuation()) else {
                    continue;
                };
                let from = row.text.len();
                let there = cell.has_contents();
                row.text.push_str(if there { cell.contents() } else { " " });
                let mut ink = color(cell.fgcolor(), l).unwrap_or(l.text);
                let mut ground = color(cell.bgcolor(), l);
                if cell.inverse() != (at == Some((r, c))) {
                    (ink, ground) = (ground.unwrap_or(l.ground), Some(ink));
                }
                if marked.as_ref().is_some_and(|m| m.contains(&(r, c))) {
                    ground = Some(l.accent.opacity(0.3));
                }
                let look = HighlightStyle {
                    color: Some(ink),
                    background_color: ground,
                    font_weight: cell.bold().then_some(FontWeight::BOLD),
                    font_style: cell.italic().then_some(FontStyle::Italic),
                    underline: cell.underline().then(|| UnderlineStyle {
                        thickness: px(1.),
                        ..UnderlineStyle::default()
                    }),
                    ..HighlightStyle::default()
                };
                match row.looks.last_mut() {
                    Some((range, last)) if *last == look => range.end = row.text.len(),
                    _ => row.looks.push((from..row.text.len(), look)),
                }
            }
            row
        };
        (0..rows.get()).map(row).collect()
    }
}

fn color(c: vt100::Color, l: &Look) -> Option<Hsla> {
    Some(match c {
        vt100::Color::Default => return None,
        vt100::Color::Rgb(r, g, b) => {
            rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)).into()
        }
        vt100::Color::Idx(i) => match i {
            // The first ones are the program's own, so that they read well on its ground.
            0 => l.text,
            1 | 9 => l.bad,
            2 | 10 => l.good,
            3 | 11 => l.warn,
            4 | 12 => l.accent,
            5 | 13 => l.violet,
            6 | 14 => l.keyword,
            7 | 8 => l.faint,
            15 => l.quiet,
            16..=231 => {
                let level = |n: u8| if n == 0 { 0 } else { 55 + u32::from(n) * 40 };
                let i = i - 16;
                rgb(level(i / 36) << 16 | level(i / 6 % 6) << 8 | level(i % 6)).into()
            }
            _ => rgb((8 + (u32::from(i) - 232) * 10) * 0x0001_0101).into(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(s: &mut Screen) -> String {
        s.scroll(isize::MAX);
        let (mut out, rows) = (String::new(), s.columns_and_rows().1);
        loop {
            let left = s.scrolled();
            let text = s.now.screen();
            for r in 0..rows.min(if left == 0 { rows } else { left as u16 }) {
                let row = text.rows(0, text.size().1.get()).nth(r.into()).unwrap();
                out.push_str(&row);
                if !text.row_wrapped(r) {
                    out.push('\n');
                }
            }
            if left == 0 {
                return out.trim_end().to_owned();
            }
            s.scroll(-(isize::try_from(rows).unwrap()));
        }
    }

    #[test]
    fn long_lines_are_whole_again_after_a_narrow_moment() {
        let long = |i: usize| format!("{i} {}", "a word and ".repeat(12).trim_end());
        let text: Vec<_> = (0..30).map(long).collect();
        let mut s = Screen::new(80, 12);
        s.write(format!("{}\r\n\x1b[?2004h\x1b[31m$\x1b[m ls", text.join("\r\n")).as_bytes());
        let was = (all(&mut s), s.now.screen().cursor_position());
        for (columns, rows) in [(20, 12), (33, 5), (200, 12), (80, 12)] {
            s.resize(columns, rows);
            assert_eq!(s.columns_and_rows(), (columns, rows));
            assert_eq!(all(&mut s), was.0, "{columns}");
            assert!(s.ways().paste);
            let (row, column) = s.now.screen().cursor_position();
            assert_eq!((row, column), (rows - 1, 4), "{columns}");
            let ink = s.now.screen().cell(row, 0).unwrap().fgcolor();
            assert_eq!(ink, vt100::Color::Idx(1));
        }
        assert_eq!(s.now.screen().cursor_position(), was.1);
    }

    #[test]
    fn wide_letters_at_the_end_of_a_row_split_no_line() {
        let mut s = Screen::new(41, 12);
        // The first one has no room for its last letter here, and the others end wherever they do.
        let long = format!("{}漢字", "漢字かな".repeat(5));
        let lines: Vec<_> = (0..30).map(|n| format!("漢{}", "x".repeat(n))).collect();
        let was = format!("{long}\n{}", lines.join("\n"));
        s.write(was.replace('\n', "\r\n").as_bytes());
        for columns in (5..60).rev().chain([90]) {
            s.resize(columns, 12);
        }
        assert_eq!(all(&mut s), was);
    }

    #[test]
    fn a_sequence_that_is_cut_in_two_is_none_the_less_one() {
        let mut s = Screen::new(40, 6);
        s.write("a\x1b[3".as_bytes());
        s.resize(30, 6);
        s.write(b"1mred \xe6\xbc");
        s.resize(20, 6);
        s.write(b"\xa2");
        assert_eq!(s.text(), "ared 漢");
        let ink = s.now.screen().cell(0, 1).unwrap().fgcolor();
        assert_eq!(ink, vt100::Color::Idx(1));
    }

    #[test]
    fn only_what_shows_is_laid_out_and_the_rest_comes_with_scrolling() {
        let mut s = Screen::new(80, 20);
        let more = |s: &mut Screen, lines: std::ops::Range<usize>| {
            for i in lines {
                s.write(format!("{i}{}\r\n", " word".repeat(i % 30)).as_bytes());
            }
        };
        more(&mut s, 0..1_000);
        for columns in (40..80).rev() {
            s.resize(columns, 20);
            let laid = s.now.screen().scrollback_len();
            assert!(laid < 4 * FEW, "{laid} at {columns}");
            more(&mut s, 0..5);
        }
        more(&mut s, 0..500);
        for columns in 40..=80 {
            s.resize(columns, 24);
        }
        assert!(s.above.len() < 10, "{}", s.above.len());
        // It is as if it had never been narrow.
        let mut same = Screen::new(80, 24);
        more(&mut same, 0..1_000);
        (0..40).for_each(|_| more(&mut same, 0..5));
        more(&mut same, 0..500);
        s.scroll(30);
        same.scroll(30);
        assert_eq!(s.text(), same.text());
        assert_eq!(all(&mut s), all(&mut same));

        // Clearing all clears that too.
        s.resize(60, 24);
        assert!(!s.above.is_empty());
        s.write(b"\x1b[H\x1b[2J\x1b[3");
        s.write(b"J$ ");
        assert_eq!(all(&mut s), "$");
    }

    #[test]
    fn the_cursor_stays_at_its_letter() {
        let mut s = Screen::new(40, 6);
        // In the middle of what is written, with something under it.
        s.write("one\r\n漢字 and quite some more of it\r\nlast\x1b[A\x1b[16G".as_bytes());
        for columns in [10, 13, 40] {
            s.resize(columns, 6);
            s.write(b"X\x08");
            let (row, column) = s.now.screen().cursor_position();
            assert_eq!((row, column), (1 + 15 / columns, 15 % columns), "{columns}");
            assert!(
                s.text().replace('\n', "").contains("and quite Xome"),
                "{}",
                s.text()
            );
        }
        assert_eq!(s.text(), "one\n漢字 and quite Xome more of it\nlast");
    }

    #[test]
    fn a_cleared_screen_stays_clear_and_a_full_one_is_left_alone() {
        let mut s = Screen::new(40, 6);
        for i in 0..20 {
            s.write(format!("line {i}\r\n").as_bytes());
        }
        s.write(b"\x1b[H\x1b[2J$ ");
        s.resize(20, 6);
        assert_eq!(
            (s.text().trim_end(), s.now.screen().cursor_position()),
            ("$", (0, 2))
        );
        s.scroll(6);
        assert!(s.text().contains("line 1"));
        s.write(b"\x1b[?1049h\x1b[3;5Hfull");
        s.resize(30, 8);
        assert_eq!(s.now.screen().cursor_position(), (2, 8));
        s.write(b"\x1b[?1049l");
        assert!(s.text().trim_end().ends_with("\n$"));
    }
}
