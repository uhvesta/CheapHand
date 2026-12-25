//! Cuts a long answer into parts that are formatted by themselves. Where it is cut depends on nothing
//! that comes later, so a part never changes again while the answer goes on.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

/// An answer shorter than this is one part.
pub(super) const LONG: usize = 2000;
/// A part goes on for at least this long.
const LEAST: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Part {
    pub range: Range<usize>,
    /// Tells its text from any other.
    pub is: u64,
    /// The level of the heading that it begins with, or 0.
    pub level: usize,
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
    let mut at = 0;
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
            if empty && !opens && at - cuts[cuts.len() - 1] >= LEAST && begins(line) {
                cuts.push(at);
            }
            if let Some(m) = mark.filter(|_| long >= 3) {
                fence = Some((m, long));
            }
        }
        empty = line.is_empty();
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
    Part {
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
