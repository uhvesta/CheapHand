//! A file as it shows in a code view: its lines, what is about to change in it, and the place where
//! something is written. The file stands as it was read; a change lies over it until it is saved, so
//! that taking one back costs nothing and what streams in only touches itself.

use std::ops::Range;

/// What a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mark {
    Plain,
    /// It is to come, and isn't in the file yet.
    Coming,
    /// It is in the file now, and wasn't before the last change.
    New,
    /// It goes once the change is saved.
    Going,
}

/// A line as it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row<'a> {
    /// Its number once all is saved, from 1. What goes has none.
    pub number: Option<usize>,
    pub mark: Mark,
    pub text: &'a str,
}

/// Lines that stand in for others.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Change {
    /// Which of the replacements it is that one call makes.
    nth: usize,
    /// The lines of the file that go.
    of: Range<usize>,
    lines: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Doc {
    pub path: String,
    lines: Vec<String>,
    /// The line with the most letters, which says how wide the view is.
    widest: usize,
    /// What is to come, from the top down.
    changes: Vec<Change>,
    /// The lines that the last changes brought.
    new: Vec<Range<usize>>,
    /// Where something is written: in which replacement, on which of its lines, and the byte there.
    caret: Option<(usize, usize, usize)>,
}

fn split(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|l| l.trim_end_matches('\r').to_owned())
        .collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

impl Doc {
    pub fn new(path: &str, text: &str) -> Self {
        let mut d = Self {
            path: path.to_owned(),
            lines: split(text),
            ..Self::default()
        };
        d.measure();
        d
    }

    fn measure(&mut self) {
        let all = self.lines.iter().enumerate();
        self.widest = all.max_by_key(|(_, l)| l.len()).map_or(0, |(i, _)| i);
    }

    /// What the file is written in, by the end of its name.
    pub fn lang(&self) -> &str {
        let name = self.path.rsplit('/').next().unwrap_or_default();
        name.rsplit_once('.').map_or("", |x| x.1)
    }

    /// How many lines show.
    pub fn len(&self) -> usize {
        self.lines.len() + self.changes.iter().map(|c| c.lines.len()).sum::<usize>()
    }

    /// Nothing is known of what the file holds.
    pub const fn is_blank(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether something in it isn't saved.
    pub const fn pending(&self) -> bool {
        !self.changes.is_empty()
    }

    /// The line at `at` among those that show: first what goes, then what comes for it.
    pub fn row(&self, at: usize) -> Option<Row<'_>> {
        // How many lines came and went above, and with that where in the file `at` is.
        let (mut came, mut gone) = (0, 0);
        for c in &self.changes {
            let i = at - came;
            if i < c.of.start {
                break;
            }
            if i < c.of.end {
                return Some(Row {
                    number: None,
                    mark: Mark::Going,
                    text: &self.lines[i],
                });
            }
            gone += c.of.len();
            if let Some(text) = c.lines.get(i - c.of.end) {
                return Some(Row {
                    number: Some(at - gone + 1),
                    mark: Mark::Coming,
                    text,
                });
            }
            came += c.lines.len();
        }
        let i = at - came;
        let new = !self.pending() && self.new.iter().any(|r| r.contains(&i));
        Some(Row {
            number: Some(at - gone + 1),
            mark: if new { Mark::New } else { Mark::Plain },
            text: self.lines.get(i)?,
        })
    }

    /// Where the lines of a change begin among those that show.
    fn begins(&self, nth: usize) -> Option<usize> {
        let at = self.changes.iter().position(|c| c.nth == nth)?;
        let above = self.changes[..at].iter().map(|c| c.lines.len());
        Some(self.changes[at].of.end + above.sum::<usize>())
    }

    /// The widest of the lines that show.
    pub fn widest(&self) -> usize {
        let above = self.changes.iter().filter(|c| c.of.end <= self.widest);
        let mut at = self.widest + above.map(|c| c.lines.len()).sum::<usize>();
        let mut width = self.lines.get(self.widest).map_or(0, String::len);
        for c in &self.changes {
            let from = self.begins(c.nth).unwrap_or_default();
            for (i, l) in c.lines.iter().enumerate() {
                if l.len() > width {
                    (at, width) = (from + i, l.len());
                }
            }
        }
        at
    }

    /// The line that shows where something is written, and the byte in it.
    pub fn caret(&self) -> Option<(usize, usize)> {
        let (nth, line, byte) = self.caret?;
        Some((self.begins(nth)? + line, byte))
    }

    /// The whole file is to become `text`, of which more may come.
    pub fn write(&mut self, text: &str, whole: bool) {
        self.put(0, 0..self.lines.len(), text, ["", ""], whole);
    }

    /// The place that reads `old` is to become `new`, of which more may come: the `nth` replacement
    /// of a call. Says whether there is such a place.
    pub fn edit(&mut self, nth: usize, old: &str, new: &str, whole: bool) -> bool {
        let Some((of, from, to)) = self.find(old) else {
            return false;
        };
        let before = self.lines[of.start][..from].to_owned();
        let last = &self.lines[of.end - 1];
        let after = last[to.min(last.len())..].to_owned();
        self.put(nth, of, new, [&before, &after], whole);
        true
    }

    /// The lines that `old` is on, where it starts in the first, and where it ends in the last.
    fn find(&self, old: &str) -> Option<(Range<usize>, usize, usize)> {
        let sought: Vec<&str> = old.split('\n').map(|l| l.trim_end_matches('\r')).collect();
        let (first, last) = (*sought.first()?, *sought.last()?);
        if old.is_empty() {
            return None;
        }
        if sought.len() == 1 {
            let mut all = self.lines.iter().enumerate();
            return all.find_map(|(i, l)| {
                let from = l.find(first)?;
                Some((i..i + 1, from, from + first.len()))
            });
        }
        // What ends with a line's end stops before the next line, also where there is none.
        let n = if last.is_empty() {
            sought.len() - 1
        } else {
            sought.len()
        };
        let fits = |at: usize| {
            let there = &self.lines[at..at + n];
            there[0].ends_with(first)
                && there[1..]
                    .iter()
                    .zip(&sought[1..])
                    .enumerate()
                    .all(|(i, (l, s))| {
                        if i + 2 == sought.len() {
                            l.starts_with(s)
                        } else {
                            l == s
                        }
                    })
        };
        let at = (0..(self.lines.len() + 1).saturating_sub(n)).find(|at| fits(*at))?;
        let from = self.lines[at].len() - first.len();
        let to = if last.is_empty() {
            usize::MAX
        } else {
            last.len()
        };
        Some((at..at + n, from, to))
    }

    fn put(
        &mut self,
        nth: usize,
        of: Range<usize>,
        text: &str,
        [before, after]: [&str; 2],
        whole: bool,
    ) {
        let mut lines = split(text);
        if lines.is_empty() || text.ends_with('\n') && !whole && after.is_empty() {
            lines.push(String::new());
        }
        lines[0].insert_str(0, before);
        let last = lines.len() - 1;
        let byte = lines[last].len();
        lines[last].push_str(after);
        // Nothing is left of a line that all was taken from.
        if whole && text.is_empty() && before.is_empty() && after.is_empty() {
            lines.clear();
        }
        // What stays the same isn't part of the change: at the end only once all of it is there.
        let was = &self.lines[of.clone()];
        let same = |(a, b): &(&String, &String)| a == b;
        let most = if whole { lines.len() } else { last };
        let front = was.iter().zip(&lines[..most]).take_while(same).count();
        let back = if whole {
            let ends = was[front..].iter().rev().zip(lines[front..].iter().rev());
            ends.take_while(same).count()
        } else {
            0
        };
        self.caret = (!whole).then_some((nth, last - front, byte));
        let change = Change {
            nth,
            of: of.start + front..of.end - back,
            lines: lines.drain(front..lines.len() - back).collect(),
        };
        self.changes.retain(|c| {
            c.nth != nth && (c.of.end <= change.of.start || c.of.start >= change.of.end)
        });
        let at = self
            .changes
            .partition_point(|c| c.of.start < change.of.start);
        self.changes.insert(at, change);
    }

    /// What was to come is in the file.
    pub fn saved(&mut self) {
        // From the bottom up, so that what is above stays where it is.
        while let Some(c) = self.changes.pop() {
            let (gone, came) = (c.of.len(), c.lines.len());
            self.new
                .retain(|r| r.end <= c.of.start || r.start >= c.of.end);
            for r in &mut self.new {
                if r.start >= c.of.end {
                    *r = r.start - gone + came..r.end - gone + came;
                }
            }
            self.new.push(c.of.start..c.of.start + came);
            self.lines.splice(c.of, c.lines);
        }
        self.caret = None;
        self.measure();
    }

    /// The file holds `text` now, whoever put it there. What differs counts as new, and what is
    /// being written goes over it once more comes.
    pub fn renewed(&mut self, text: &str) {
        let lines = split(text);
        self.changes.clear();
        self.caret = None;
        if lines == self.lines {
            return;
        }
        let same = |(a, b): &(&String, &String)| a == b;
        let front = self.lines.iter().zip(&lines).take_while(same).count();
        let ends = self.lines[front..]
            .iter()
            .rev()
            .zip(lines[front..].iter().rev());
        let back = ends.take_while(same).count();
        self.new.clear();
        self.new.push(front..lines.len() - back);
        self.lines = lines;
        self.measure();
    }

    /// It didn't come to it: the file is as it was.
    pub fn dropped(&mut self) {
        self.changes.clear();
        self.caret = None;
    }

    /// Nothing in it counts as new any more.
    pub fn seen(&mut self) {
        self.new.clear();
    }

    /// The line that shows what is being written, or what was last.
    pub fn place(&self) -> Option<usize> {
        if let Some((line, _)) = self.caret() {
            return Some(line);
        }
        match self.changes.first() {
            Some(c) => Some(c.of.start),
            None => self.new.last().map(|r| r.start),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(d: &Doc) -> String {
        let mut out = String::new();
        for i in 0..d.len() {
            let r = d.row(i).unwrap();
            let mark = match r.mark {
                Mark::Plain => ' ',
                Mark::Coming => '+',
                Mark::New => '*',
                Mark::Going => '-',
            };
            let number = r.number.map(|n| n.to_string()).unwrap_or_default();
            out.push_str(&format!("{number}{mark}{}\n", r.text));
        }
        assert!(d.row(d.len()).is_none());
        out
    }

    #[test]
    fn an_edit_comes_in_piece_by_piece() {
        let mut d = Doc::new("a.rs", "one\ntwo\nthree\nfour\n");
        assert!(d.edit(0, "two\nthree", "two\nth", false));
        assert_eq!(shown(&d), "1 one\n2 two\n-three\n3+th\n4 four\n");
        assert_eq!(d.caret(), Some((3, 2)));
        assert!(d.edit(0, "two\nthree", "two\nthird\nand", true));
        assert_eq!(shown(&d), "1 one\n2 two\n-three\n3+third\n4+and\n5 four\n");
        assert_eq!(d.caret(), None);
        d.saved();
        assert_eq!(shown(&d), "1 one\n2 two\n3*third\n4*and\n5 four\n");
        assert!(!d.pending());
    }

    #[test]
    fn a_part_of_a_line_keeps_the_rest() {
        let mut d = Doc::new("a.rs", "let a = b - c; // so\n");
        assert!(d.edit(0, "b - c", "b.min", false));
        assert_eq!(shown(&d), "-let a = b - c; // so\n1+let a = b.min; // so\n");
        assert_eq!(d.caret(), Some((1, 13)));
        d.dropped();
        assert_eq!(shown(&d), "1 let a = b - c; // so\n");
        assert!(!d.edit(0, "nowhere", "", true));
    }

    #[test]
    fn lines_can_go() {
        let mut d = Doc::new("a", "one\ntwo\nthree");
        assert!(d.edit(0, "two\n", "", true));
        assert_eq!(shown(&d), "1 one\n-two\n2 three\n");
        d.saved();
        assert_eq!(shown(&d), "1 one\n2 three\n");
        assert!(d.edit(0, "one\nth", "th", true));
        d.saved();
        assert_eq!(shown(&d), "1 three\n");
    }

    #[test]
    fn a_new_file_and_one_written_over() {
        let mut d = Doc::new("a", "");
        d.write("", false);
        assert_eq!(d.caret(), Some((0, 0)));
        d.write("one\n", false);
        assert_eq!(shown(&d), "1+one\n2+\n");
        assert_eq!(d.caret(), Some((1, 0)));
        d.write("one\ntwo\n", true);
        d.saved();
        assert_eq!(shown(&d), "1*one\n2*two\n");
        d.seen();
        d.write("zero\ntwo\n", true);
        assert_eq!(shown(&d), "-one\n1+zero\n2 two\n");
        assert_eq!(d.widest(), 1);
    }

    #[test]
    fn marks_move_with_what_changes_above() {
        let mut d = Doc::new("a", "1\n2\n3\n4\n5");
        for (old, new) in [("4", "four"), ("1", "one\nmore"), ("2", "two")] {
            assert!(d.edit(0, old, new, true));
            d.saved();
        }
        assert_eq!(shown(&d), "1*one\n2*more\n3*two\n4 3\n5*four\n6 5\n");
    }

    #[test]
    fn one_call_changes_several_places() {
        let mut d = Doc::new("a", "1\n2\n3\n4\n5");
        assert!(d.edit(0, "4", "four", true));
        assert!(d.edit(1, "2", "two\nand a ha", false));
        assert_eq!(
            shown(&d),
            "1 1\n-2\n2+two\n3+and a ha\n4 3\n-4\n5+four\n6 5\n"
        );
        assert_eq!((d.caret(), d.widest()), (Some((3, 8)), 3));
        assert!(d.edit(1, "2", "two", true));
        d.saved();
        assert_eq!(shown(&d), "1 1\n2*two\n3 3\n4*four\n5 5\n");
    }

    #[test]
    fn a_long_file_is_quick() {
        let text = "fn a() { b(1, \"two\"); }\n".repeat(100_000);
        let mut d = Doc::new("a.rs", &text);
        let from = std::time::Instant::now();
        assert!(d.edit(0, "fn a() { b(1", "fn c() { b(2", true));
        for i in 0..50_000 {
            assert!(d.row(i * 2).is_some());
        }
        let took = from.elapsed();
        assert!(took.as_millis() < 500, "{took:?}");
    }
}
