//! What a shell writes, as lines of text in their colors.

use gpui::{FontStyle, FontWeight, HighlightStyle, Hsla, UnderlineStyle, px, rgb};

use crate::look::Look;

/// Lines that are kept once they are off the top.
const BACK: usize = 5_000;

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

pub struct Screen(vt100::Parser, bool);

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

/// A line as it was written, however many rows it took: its letters, each with its look.
#[derive(Default)]
struct Line(Vec<(String, String)>);

impl Line {
    /// Takes in a row. One that ends the line has nothing at its end.
    fn add(&mut self, s: &vt100::Screen, row: u16, goes_on: bool) {
        let from = self.0.len();
        for c in 0..s.size().1.get() {
            let Some(cell) = s.cell(row, c) else { continue };
            // The second half of a wide letter has a place, and nothing to write.
            let text = match cell.contents() {
                "" if !cell.is_wide_continuation() => " ",
                t => t,
            };
            self.0.push((text.to_owned(), look_of(cell)));
        }
        while !goes_on
            && self.0.len() > from
            && self.0.last().is_some_and(|l| l.0 == " " && l.1.is_empty())
        {
            self.0.pop();
        }
    }

    fn write(&self, out: &mut String) {
        let mut now = "";
        for (text, look) in &self.0 {
            if now != look && !text.is_empty() {
                out.push_str("\x1b[m");
                out.push_str(look);
                now = look;
            }
            out.push_str(text);
        }
        if !now.is_empty() {
            out.push_str("\x1b[m");
        }
    }
}

/// What gives letters the look of this one, or nothing for the usual one.
fn look_of(cell: &vt100::Cell) -> String {
    let mut all = Vec::new();
    for (is, n) in [
        (cell.bold(), "1"),
        (cell.dim(), "2"),
        (cell.italic(), "3"),
        (cell.underline(), "4"),
        (cell.inverse(), "7"),
    ] {
        if is {
            all.push(n.to_owned());
        }
    }
    for (color, n) in [(cell.fgcolor(), 38), (cell.bgcolor(), 48)] {
        match color {
            vt100::Color::Default => {}
            vt100::Color::Idx(i) => all.push(format!("{n};5;{i}")),
            vt100::Color::Rgb(r, g, b) => all.push(format!("{n};2;{r};{g};{b}")),
        }
    }
    if all.is_empty() {
        return String::new();
    }
    format!("\x1b[{}m", all.join(";"))
}

impl Screen {
    pub fn new(columns: u16, rows: u16) -> Self {
        Self(vt100::Parser::new(some(rows), some(columns), BACK), false)
    }

    pub fn write(&mut self, bytes: &[u8]) {
        self.1 = true;
        self.0.process(bytes);
    }

    /// Whether anything was ever written.
    pub const fn used(&self) -> bool {
        self.1
    }

    pub fn columns_and_rows(&self) -> (u16, u16) {
        let (rows, columns) = self.0.screen().size();
        (columns.get(), rows.get())
    }

    /// Goes back through what went off the top, by lines, or with less than 0 forward again.
    pub fn scroll(&mut self, lines: isize) {
        let now = self.0.screen().scrollback();
        self.0
            .screen_mut()
            .set_scrollback(now.saturating_add_signed(lines));
    }

    pub fn scrolled(&self) -> usize {
        self.0.screen().scrollback()
    }

    pub fn ways(&self) -> Ways {
        let s = self.0.screen();
        Ways {
            arrows: s.application_cursor(),
            paste: s.bracketed_paste(),
        }
    }

    pub fn text(&self) -> String {
        self.0.screen().contents()
    }

    /// The text between two places, each a line and a column, whichever comes first.
    pub fn between(&self, a: (u16, u16), b: (u16, u16)) -> String {
        let (from, to) = if a <= b { (a, b) } else { (b, a) };
        let s = self.0.screen();
        s.contents_between(from.0, from.1, to.0, to.1)
    }

    /// Gives it another size. Lines that are too long for it go on in the next row, and come
    /// together again once there is room.
    pub fn resize(&mut self, columns: u16, rows: u16) {
        let s = self.0.screen();
        // A program that has all of the screen draws it again itself.
        if s.alternate_screen() || s.size().1.get() == columns {
            return self.0.set_size(some(rows), some(columns));
        }
        let (back, off) = (s.scrollback_len(), s.scrollback());
        let (high, _) = s.size();
        let high = usize::from(high.get());
        let at = s.cursor_position();
        let (at, column) = (back + usize::from(at.0), usize::from(at.1));

        let mut lines = vec![Line::default()];
        // Where the cursor is: in which line, and at which letter. And the first line on the screen.
        let (mut cursor, mut top) = ((0, 0), 0);
        let mut row = 0;
        while row < back + high {
            self.0.screen_mut().set_scrollback(back.saturating_sub(row));
            let s = self.0.screen();
            let n = if row < back {
                high.min(back - row)
            } else {
                high
            };
            for r in 0..n {
                let here = lines.len() - 1;
                if row + r == back {
                    top = here;
                }
                if row + r == at {
                    cursor = (here, lines[here].0.len() + column);
                }
                let goes_on = s.row_wrapped(r as u16);
                lines[here].add(s, r as u16, goes_on);
                if !goes_on {
                    lines.push(Line::default());
                }
            }
            row += n;
        }
        self.0.screen_mut().set_scrollback(0);
        let last = lines.iter().rposition(|l| !l.0.is_empty()).unwrap_or(0);
        lines.truncate(last.max(cursor.0) + 1);

        let mut out = String::new();
        // How many rows are below the cursor in the end, and how many there are on the screen.
        let (mut below, mut used) = (0, 0);
        let wide = usize::from(columns);
        for (i, l) in lines.iter().enumerate() {
            if i > 0 {
                out.push_str("\r\n");
            }
            l.write(&mut out);
            let long = if i == cursor.0 { cursor.1 + 1 } else { 0 };
            let takes = l.0.len().max(long).div_ceil(wide).max(1);
            if i >= top {
                used += takes;
            }
            if i == cursor.0 {
                below = l.0.len().div_ceil(wide).max(1) as isize - 1 - (cursor.1 / wide) as isize;
            } else if i > cursor.0 {
                below += takes as isize;
            }
        }
        // After the screen was cleared nothing of before comes back to it.
        let empty = (back + high).saturating_sub(at + 1);
        let room = if back > 0 && last <= cursor.0 {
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
        out.push_str(&format!("\x1b[{}G", cursor.1 % wide + 1));
        let s = self.0.screen();
        out.push_str(&s.attributes_formatted());
        out.push_str(&s.input_mode_formatted());
        if s.hide_cursor() {
            out.push_str("\x1b[?25l");
        }
        let mut new = vt100::Parser::new(some(rows), some(columns), BACK);
        new.process(out.as_bytes());
        new.screen_mut().set_scrollback(off);
        self.0 = new;
    }

    /// The lines, with what is between two places marked.
    pub fn rows(&self, l: &Look, cursor: bool, marked: Option<[(u16, u16); 2]>) -> Vec<Row> {
        let marked = marked.map(|[a, b]| if a <= b { a..b } else { b..a });
        let s = self.0.screen();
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
            let text = s.0.screen();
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
        let was = (all(&mut s), s.0.screen().cursor_position());
        for (columns, rows) in [(20, 12), (33, 5), (200, 12), (80, 12)] {
            s.resize(columns, rows);
            assert_eq!(s.columns_and_rows(), (columns, rows));
            assert_eq!(all(&mut s), was.0, "{columns}");
            assert!(s.ways().paste);
            let (row, column) = s.0.screen().cursor_position();
            assert_eq!((row, column), (rows - 1, 4), "{columns}");
            let ink = s.0.screen().cell(row, 0).unwrap().fgcolor();
            assert_eq!(ink, vt100::Color::Idx(1));
        }
        assert_eq!(s.0.screen().cursor_position(), was.1);
    }

    #[test]
    fn the_cursor_stays_at_its_letter() {
        let mut s = Screen::new(40, 6);
        // In the middle of what is written, with something under it.
        s.write("one\r\n漢字 and quite some more of it\r\nlast\x1b[A\x1b[16G".as_bytes());
        for columns in [10, 13, 40] {
            s.resize(columns, 6);
            s.write(b"X\x08");
            let (row, column) = s.0.screen().cursor_position();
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
            (s.text().trim_end(), s.0.screen().cursor_position()),
            ("$", (0, 2))
        );
        s.scroll(6);
        assert!(s.text().contains("line 1"));
        s.write(b"\x1b[?1049h\x1b[3;5Hfull");
        s.resize(30, 8);
        assert_eq!(s.0.screen().cursor_position(), (2, 8));
        s.write(b"\x1b[?1049l");
        assert!(s.text().trim_end().ends_with("\n$"));
    }
}
