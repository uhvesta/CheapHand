//! What a shell writes, as lines of text in their colors.

use gpui::{FontStyle, FontWeight, HighlightStyle, Hsla, UnderlineStyle, px, rgb};

use crate::look::Look;

/// Lines that are kept once they are off the top.
const BACK: usize = 5_000;

/// A shell of the person's own.
pub struct Terminal {
    pub id: u64,
    pub session: String,
    pub name: String,
    pub screen: Screen,
}

pub struct Screen(vt100::Parser);

pub struct Row {
    pub text: String,
    pub looks: Vec<(std::ops::Range<usize>, HighlightStyle)>,
}

fn some(n: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(n).unwrap_or(std::num::NonZeroU16::MIN)
}

impl Screen {
    pub fn new(columns: u16, rows: u16) -> Self {
        Self(vt100::Parser::new(some(rows), some(columns), BACK))
    }

    pub fn write(&mut self, bytes: &[u8]) {
        self.0.process(bytes);
    }

    pub fn resize(&mut self, columns: u16, rows: u16) {
        self.0.set_size(some(rows), some(columns));
    }

    pub fn rows(&self, l: &Look, cursor: bool) -> Vec<Row> {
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
