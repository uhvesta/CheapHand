//! Styled text in lines, cut to the width there is.

use std::ops::Range;

use cheaphand_view::{MOST_CODE, Painter, Token};
use compact_str::CompactString;
use smallvec::{SmallVec, smallvec};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// What a piece of text is, from which the theme makes its color.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Ink {
    #[default]
    Text,
    Quiet,
    Faint,
    /// The lines around and between things.
    Rule,
    Accent,
    Ok,
    Warn,
    Danger,
    /// The agent goes on by itself.
    Pilot,
    /// A command of the user's own.
    Shell,
    Code(Token),
    /// Code on a line that came or went, which has the color of that where nothing shows it behind
    /// the line.
    Came(Token),
    Went(Token),
}

/// What is behind a line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Ground {
    #[default]
    None,
    /// The user's own words.
    Said,
    /// What takes them, and the questions and lists that come in its place.
    Sheet,
    /// A line of a list that is picked.
    Chosen,
    /// Something in a sheet that stands for itself, such as a command to be approved.
    Well,
    Added,
    Removed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Look {
    pub ink: Ink,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub reverse: bool,
    /// It stands for more, which a click opens.
    pub pill: bool,
}

impl Look {
    pub const fn of(ink: Ink) -> Self {
        Self {
            ink,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            reverse: false,
            pill: false,
        }
    }

    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub const fn pill(mut self) -> Self {
        self.pill = true;
        self
    }

    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
}

pub(crate) const TEXT: Look = Look::of(Ink::Text);
pub(crate) const QUIET: Look = Look::of(Ink::Quiet);
pub(crate) const PILL: Look = Look::of(Ink::Accent).pill();
pub(crate) const FAINT: Look = Look::of(Ink::Faint);
pub(crate) const RULE: Look = Look::of(Ink::Rule);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Span {
    /// Most are a word, a mark or a few blanks, which take no memory of their own.
    pub text: CompactString,
    pub look: Look,
}

/// How a line goes on from the one before: not at all, or because that was too long, with so many
/// spaces where it was broken as the text has there, or none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Join {
    #[default]
    Not,
    Tight,
    Spaced(usize),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Line {
    pub spans: SmallVec<[Span; 2]>,
    /// How many of its first columns are marks and not text.
    pub margin: usize,
    pub join: Join,
    pub ground: Ground,
}

impl Line {
    pub fn of(text: impl AsRef<str> + Into<CompactString>, look: Look) -> Self {
        let mut l = Self::default();
        l.add(text, look);
        l
    }

    pub fn add(&mut self, text: impl AsRef<str> + Into<CompactString>, look: Look) {
        if text.as_ref().is_empty() {
            return;
        }
        match self.spans.last_mut() {
            Some(s) if s.look == look => s.text.push_str(text.as_ref()),
            _ => self.spans.push(Span {
                text: text.into(),
                look,
            }),
        }
    }

    /// The words alone.
    pub fn text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    pub fn width(&self) -> usize {
        self.spans.iter().map(|s| width_of(&s.text)).sum()
    }

    /// The line with `mark` before it, which isn't text.
    pub fn after(mut self, mark: &str, look: Look) -> Self {
        self.margin += width_of(mark);
        if !mark.is_empty() {
            let text = mark.into();
            self.spans.insert(0, Span { text, look });
        }
        self
    }

    /// Cuts it at columns: what is before `from`, up to `to`, and after.
    pub fn cut(&self, from: usize, to: usize) -> [Self; 3] {
        let mut parts = [(); 3].map(|()| Self::default());
        let mut col = 0;
        for s in &self.spans {
            // The part that the text is in, and where that begins.
            let (mut now, mut begins) = (0, 0);
            for (at, g) in s.text.grapheme_indices(true) {
                let w = width_of(g);
                let part = if col + w.max(1) <= from {
                    0
                } else if col < to {
                    1
                } else {
                    2
                };
                if part != now {
                    parts[now].add(&s.text[begins..at], s.look);
                    (now, begins) = (part, at);
                }
                col += w;
            }
            parts[now].add(&s.text[begins..], s.look);
        }
        parts
    }

    /// The line with columns `from` to `to` marked. The margin isn't text, so it never is.
    pub fn marked(&self, from: usize, to: usize) -> Self {
        let [a, mut b, c] = self.cut(from.max(self.margin), to);
        for s in &mut b.spans {
            s.look.reverse = !s.look.reverse;
        }
        let mut out = Self {
            spans: a.spans,
            ..self.clone()
        };
        out.spans.extend(b.spans);
        out.spans.extend(c.spans);
        out
    }
}

/// The columns that `s` takes.
pub(crate) fn width_of(s: &str) -> usize {
    if s.is_ascii() { s.len() } else { s.width() }
}

/// `s` cut to `width` columns, with `…` in place of what went.
pub(crate) fn fit(s: &str, width: usize) -> String {
    if width_of(s) <= width {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut col = 0;
    for g in s.graphemes(true) {
        col += width_of(g);
        if col + 1 > width {
            break;
        }
        out.push_str(g);
    }
    if width > 0 {
        out.push('…');
    }
    out
}

/// Where to break a text without line ends so that each part takes at most `width` columns:
/// between words where there is a place, else between characters.
pub(crate) fn breaks(text: &str, width: usize) -> SmallVec<[(Range<usize>, Join); 4]> {
    let width = width.max(1);
    if width_of(text) <= width {
        return smallvec![(0..text.len(), Join::Not)];
    }
    let mut out = SmallVec::new();
    let mut join = Join::Not;
    // The begin of the line, the end of its last word that fits and where the next one begins.
    let mut from = 0;
    let mut word: Option<(usize, usize)> = None;
    let mut col = 0;
    let mut in_space = false;
    let mut at = 0;
    while let Some(g) = text[at..].graphemes(true).next() {
        let end = at + g.len();
        let space = g == " ";
        let w = width_of(g);
        if col + w > width {
            if space {
                // The space itself is where the line ends.
                let stop = if in_space {
                    word.map_or(at, |x| x.0)
                } else {
                    at
                };
                out.push((from..stop, join));
                from = at + text[at..].len() - text[at..].trim_start_matches(' ').len();
                join = Join::Spaced(from - stop);
            } else if let Some((stop, next)) = word {
                out.push((from..stop, join));
                from = next;
                join = Join::Spaced(next - stop);
            } else {
                // One that is wider than all there is has to go somewhere.
                let stop = if at == from { end } else { at };
                out.push((from..stop, join));
                from = stop;
                join = Join::Tight;
            }
            at = from;
            word = None;
            col = 0;
            in_space = false;
            continue;
        }
        col += w;
        if space {
            // The blanks a line begins with belong to it.
            if !in_space && !text[from..at].trim().is_empty() {
                word = Some((at, end));
            } else if let Some(x) = word.as_mut().filter(|_| in_space) {
                x.1 = end;
            }
        }
        in_space = space;
        at = end;
    }
    if from < text.len() || out.is_empty() {
        out.push((from..text.len(), join));
    }
    out
}

/// A piece of text and what it is, whoever holds it.
pub(crate) trait Styled {
    fn parts(&self) -> (&str, Look);
}

impl Styled for Span {
    fn parts(&self) -> (&str, Look) {
        (&self.text, self.look)
    }
}

/// Lays styled text without line ends out in lines of `width` columns.
pub(crate) fn flow<S: Styled>(spans: &[S], width: usize) -> Vec<Line> {
    let one;
    let text = match spans {
        [s] => s.parts().0,
        _ => {
            let all = spans.iter().map(|s| s.parts().0);
            let mut text = String::with_capacity(all.clone().map(str::len).sum());
            text.extend(all);
            one = text;
            &one
        }
    };
    // The span that the line before ended in, and where that begins in the text.
    let (mut first, mut begins) = (0, 0);
    breaks(text, width)
        .into_iter()
        .map(|(r, join)| {
            let mut l = Line {
                join,
                ..Line::default()
            };
            // What is alike goes in at once, so that it takes no more room than it has to.
            let mut like = (r.start, TEXT);
            while let Some((part, look)) = spans.get(first).map(S::parts) {
                let end = begins + part.len();
                let (a, b) = (r.start.max(begins), r.end.min(end));
                if a < b && look != like.1 {
                    l.add(&text[like.0..a], like.1);
                    like = (a, look);
                }
                if end > r.end {
                    break;
                }
                first += 1;
                begins = end;
            }
            l.add(&text[like.0..r.end], like.1);
            l
        })
        .collect()
}

/// Lays plain text out in lines of `width` columns.
pub(crate) fn wrap(text: &str, width: usize, look: Look) -> Vec<Line> {
    let mut out = Vec::new();
    for l in cheaphand_view::clean(text).split('\n') {
        for (r, join) in breaks(l, width) {
            out.push(Line {
                join,
                ..Line::of(&l[r], look)
            });
        }
    }
    out
}

/// Lays code out in lines of `width` columns, in the colors of its language. Without one that is
/// known it looks like `plain`.
pub(crate) fn wrap_code(text: &str, lang: &str, width: usize, plain: Look) -> Vec<Line> {
    let text = cheaphand_view::clean(text);
    let mut painter = Painter::new(lang);
    if !painter.knows() || text.len() > MOST_CODE {
        return wrap(&text, width, plain);
    }
    let mut out = Vec::new();
    for l in text.split('\n') {
        out.extend(flow(&code_spans(painter.paint(l), Ink::Code), width));
    }
    out
}

/// The pieces of a line of code.
pub(crate) fn code_spans(pieces: Vec<(Token, &str)>, ink: fn(Token) -> Ink) -> Vec<Span> {
    let one = |(token, text): (Token, &str)| Span {
        text: text.into(),
        look: Look::of(ink(token)),
    };
    pieces.into_iter().map(one).collect()
}

/// Puts `mark` in front of the first line and blanks in front of the others.
pub(crate) fn marked(mark: &str, look: Look, lines: Vec<Line>) -> Vec<Line> {
    let blank = " ".repeat(width_of(mark));
    lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            if i == 0 {
                l.after(mark, look)
            } else {
                l.after(&blank, TEXT)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str, width: usize) -> Vec<String> {
        wrap(text, width, TEXT).iter().map(Line::text).collect()
    }

    #[test]
    fn long_lines_break_between_words() {
        assert_eq!(rows("aaaa bbbb cccc", 9), ["aaaa bbbb", "cccc"]);
        assert_eq!(rows("aaaa bbbb  cccc", 10), ["aaaa bbbb", "cccc"]);
        assert_eq!(rows("aaaaaaaaaaaa b", 5), ["aaaaa", "aaaaa", "aa b"]);
        assert_eq!(
            rows("    indented text here", 14),
            ["    indented", "text here"]
        );
        assert_eq!(rows("        x", 4), ["    ", "x"]);
        assert_eq!(rows("", 9), [""]);
        assert_eq!(rows("日本語日本語", 5), ["日本", "語日", "本語"]);
        assert_eq!(rows("日", 1), ["日"]);
    }

    #[test]
    fn nothing_gets_lost_or_too_wide() {
        let words = [
            "a",
            "bb  ",
            " ccc",
            "日本",
            "é",
            "x/y/z-long-word",
            "   ",
            "👩‍💻",
        ];
        let mut seed = 7_usize;
        for round in 0..400 {
            let mut text = String::new();
            for _ in 0..round % 23 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345) >> 1;
                text.push_str(words[seed % words.len()]);
                if seed.is_multiple_of(3) {
                    text.push(' ');
                }
            }
            let width = 2 + round % 17;
            let mut last = 0;
            for (r, _) in breaks(&text, width) {
                assert!(width_of(&text[r.clone()]) <= width, "{text:?} {width}");
                assert!(r.start >= last && text[last..r.start].trim().is_empty());
                last = r.end;
            }
            assert!(text[last..].trim().is_empty(), "{text:?} {width}");
        }
    }

    #[test]
    fn a_part_of_a_line_is_marked() {
        let l = Line::of("ab", TEXT).after("› ", FAINT);
        assert_eq!((l.margin, l.width()), (2, 4));
        let m = l.marked(0, 3);
        let marked: String = m
            .spans
            .iter()
            .filter(|s| s.look.reverse)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(marked, "a");
        let [_, b, _] = Line::of("日本語", TEXT).cut(2, 4);
        assert_eq!(b.text(), "本");
        assert_eq!(fit("日本語", 5), "日本…");
        assert_eq!(fit("abc", 3), "abc");
    }
}
