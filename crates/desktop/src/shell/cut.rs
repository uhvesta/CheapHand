//! Cuts a long answer into parts that are formatted by themselves. Where it is cut depends on nothing
//! that comes later, so a part never changes again while the answer goes on.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

/// An answer shorter than this is one part.
pub(super) const LONG: usize = 2000;
/// A part goes on for at least this long.
const LEAST: usize = 1000;
/// A paragraph longer than this is cut between two words: to paint one takes as long as its length
/// times its lines, which for a megabyte is a minute.
const PARAGRAPH: usize = 6000;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Part {
    pub range: Range<usize>,
    /// Tells its text from any other.
    pub is: u64,
    /// The level of the heading that it begins with, or 0.
    pub level: usize,
    /// What stands between it and the part before it.
    pub after: &'static str,
}

pub(super) fn heading(line: &str) -> usize {
    let n = line.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&n) && line[n..].starts_with(' ') {
        n
    } else {
        0
    }
}

/// Whether a line that begins like this, after an empty one, has nothing to do with what is above it.
/// Not so for what may be one more item of a list, more of one, a definition or a rule. As more of
/// the line comes a no may turn into a yes, but never the other way around.
fn begins(line: &str) -> bool {
    let mut cs = line.chars();
    match cs.next() {
        Some('*') => cs.next() == Some('*') && cs.next().is_some_and(|c| c != '*' && c != ' '),
        Some(c) => !(c.is_ascii_digit() || c.is_whitespace() || "-+<[_".contains(c)),
        None => false,
    }
}

pub(super) fn parts_of(t: &str) -> Vec<Part> {
    let mut cuts = vec![0];
    let mut fence: Option<(char, usize)> = None;
    let (mut empty, mut opens) = (false, true);
    let (mut at, mut before) = (0, "");
    for full in t.split_inclusive('\n') {
        let line = full.trim_end();
        let inner = line.trim_start();
        let mark = inner.chars().next().filter(|c| "`~".contains(*c));
        let long = mark.map_or(0, |m| inner.chars().take_while(|c| *c == m).count());
        if let Some((m, n)) = fence {
            if mark == Some(m) && long >= n && inner.len() == long {
                fence = None;
            }
        } else {
            // What it says elsewhere may mean something here.
            if line.starts_with('<') || line.starts_with('[') && line.contains("]:") {
                return vec![part(t, 0..t.len())];
            }
            let so_far = at - cuts[cuts.len() - 1];
            let table = line.starts_with('|') || before.starts_with('|');
            let goes_on = !empty && !table && so_far >= PARAGRAPH;
            // Within a paragraph no definition begins.
            let begins = begins(line) || goes_on && line.starts_with('[');
            if (empty && !opens && so_far >= LEAST || goes_on) && begins {
                cuts.push(at);
            }
            let mut rest = full;
            while !table && rest.len() > PARAGRAPH {
                let most = rest.floor_char_boundary(PARAGRAPH);
                let to = rest[..most].rfind(' ').map_or(most, |i| i + 1);
                rest = &rest[to..];
                cuts.push(at + full.len() - rest.len());
            }
            if let Some(m) = mark.filter(|_| long >= 3) {
                fence = Some((m, long));
            }
        }
        empty = line.is_empty();
        before = line;
        if !empty {
            // A heading stays with what is under it.
            opens = fence.is_none() && heading(line) > 0;
        }
        at += full.len();
    }
    let ends = cuts.iter().skip(1).copied().chain([t.len()]);
    { cuts.iter().zip(ends) }
        .map(|(from, to)| part(t, *from..to))
        .collect()
}

fn part(t: &str, range: Range<usize>) -> Part {
    let mut h = DefaultHasher::new();
    let words = &t[range.clone()];
    words.hash(&mut h);
    let before = &t[..range.start];
    let last = before.trim_end_matches([' ', '\t', '\r']);
    let after = match last.strip_suffix('\n') {
        Some(rest) if rest.trim_end_matches([' ', '\t', '\r']).ends_with('\n') => "\n\n",
        Some(_) => "\n",
        None if last.len() < before.len() => " ",
        None => "",
    };
    Part {
        after,
        is: h.finish(),
        level: heading(words.lines().next().unwrap_or_default()),
        range,
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use super::*;

    fn long() -> String {
        let mut t = String::new();
        for i in 0..60 {
            let _ = write!(
                t,
                "## Part {i}\n\nIt has **words**, and `code` too, {}.\n\n1. One\n\n2. Two\n\n   More of it\n\n- a\n\n**So** it goes.\n\n```rust\nfn a() {{\n\nlet b = 1;\n\n}}\n```\n\n| a | b |\n|--|--|\n| 1 | 2 |\n\n",
                "on and on ".repeat(i % 7)
            );
        }
        t
    }

    #[test]
    fn parts_stay_while_it_goes_on() {
        let t = long();
        let whole = parts_of(&t);
        assert!(whole.len() > 10, "{}", whole.len());
        for to in (0..=t.len()).filter(|i| t.is_char_boundary(*i)) {
            let some = parts_of(&t[..to]);
            let n = some.len() - 1;
            assert_eq!(some[..n], whole[..n], "{:?}", &t[..to]);
        }
    }

    #[test]
    fn a_paragraph_without_an_end_is_cut_too() {
        let short = |t: &str| {
            let all = parts_of(t);
            assert_eq!(all.last().unwrap().range.end, t.len());
            assert!(
                all.iter()
                    .all(|p| (1..=PARAGRAPH + 100).contains(&p.range.len()))
            );
            // The parts stay while it goes on.
            for to in (0..t.len()).step_by(997).filter(|i| t.is_char_boundary(*i)) {
                let some = parts_of(&t[..to]);
                let n = some.len() - 1;
                assert_eq!(some[..n], all[..n]);
            }
        };
        short(&"é".repeat(20_000));
        short(&"some words ".repeat(5000));
        short(&"a line, and no empty one\n".repeat(3000));
        short(&"[a line] and no empty one\n".repeat(3000));
        // It says what they are put together with again.
        let after = |t: &str| parts_of(t)[1].after;
        assert_eq!(after(&"é".repeat(20_000)), "");
        assert_eq!(after(&"a line\n".repeat(3000)), "\n");
        assert_eq!(after(&long()), "\n\n");
        let words = "some words ".repeat(5000);
        assert_eq!(after(&words), " ");
        let at = parts_of(&words)[0].range.end;
        assert_eq!(&words[at - 1..at], " ");
        let table = format!("| a |\n|--|\n{}", "| 1 |\n".repeat(5000));
        assert_eq!(parts_of(&table).len(), 1);
    }

    #[test]
    fn nothing_is_cut_where_it_belongs_together() {
        let t = long();
        for p in &parts_of(&t)[1..] {
            let words = &t[p.range.clone()];
            assert!(words.starts_with(['#', '*', '|', '`', 'I']), "{words}");
            assert_eq!(words.matches("```").count() % 2, 0, "{words}");
        }
        let list: String = (0..500).map(|i| format!("{i}. It\n\n")).collect();
        assert_eq!(parts_of(&list).len(), 1);
        let refers = format!("{t}\n[a]: https://example.com\n");
        assert_eq!(parts_of(&refers).len(), 1);
    }
}
