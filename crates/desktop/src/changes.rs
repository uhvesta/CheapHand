//! A diff, taken apart into lines that can be drawn one by one.

use std::ops::Range;

use cheaphand_protocol::{Side, Spot};
use cheaphand_view::clean;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The name of a file, which folds what is under it.
    File,
    /// Where in the file the next lines are.
    Place,
    Same,
    Added,
    Removed,
    /// What there is to say of a file, such as that it is new.
    Said,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub text: String,
    /// Its numbers in the file before and after.
    pub old: Option<u32>,
    pub new: Option<u32>,
    /// Which file it belongs to.
    pub file: usize,
    /// The part of it that differs from the line it replaces, or that replaces it.
    pub differs: Option<Range<usize>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub lines: Vec<Line>,
    pub files: Vec<File>,
    /// Longest line in letters.
    pub widest: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub add: usize,
    pub del: usize,
}

/// More than this isn't read by anybody.
const MOST: usize = 60_000;

impl Changes {
    pub fn read(diff: &str) -> Self {
        const SAID: [&str; 6] = [
            "new file",
            "deleted file",
            "rename from",
            "rename to",
            "Binary files",
            "new mode",
        ];
        let mut c = Self::default();
        let (mut old, mut new) = (0, 0);
        // Until its first change a file's part is headers, of which its names are enough.
        let mut head = true;
        let diff = clean(diff);
        for line in diff.lines().take(MOST) {
            let at = c.files.len().saturating_sub(1);
            if let Some(names) = line.strip_prefix("diff --git ") {
                head = true;
                let name = names.rsplit_once(" b/").map_or(names, |x| x.1);
                c.files.push(File {
                    name: name.to_owned(),
                    ..File::default()
                });
                c.put(Kind::File, name, (None, None), c.files.len() - 1);
            } else if line.starts_with("@@") {
                if c.files.is_empty() {
                    c.files.push(File::default());
                }
                head = false;
                (old, new) = places(line);
                c.put(Kind::Place, line, (None, None), at);
            } else if head {
                if SAID.iter().any(|h| line.starts_with(h)) {
                    c.put(Kind::Said, line, (None, None), at);
                }
            } else {
                let rest = line.get(1..).unwrap_or_default();
                match line.as_bytes().first() {
                    Some(b'+') => {
                        c.put(Kind::Added, rest, (None, Some(new)), at);
                        c.files[at].add += 1;
                        new += 1;
                    }
                    Some(b'-') => {
                        c.put(Kind::Removed, rest, (Some(old), None), at);
                        c.files[at].del += 1;
                        old += 1;
                    }
                    Some(b'\\') => c.put(Kind::Said, rest.trim(), (None, None), at),
                    _ => {
                        c.put(Kind::Same, rest, (Some(old), Some(new)), at);
                        old += 1;
                        new += 1;
                    }
                }
            }
        }
        c.compare();
        c
    }

    pub fn add(&self) -> usize {
        self.files.iter().map(|f| f.add).sum()
    }

    pub fn del(&self) -> usize {
        self.files.iter().map(|f| f.del).sum()
    }

    fn put(&mut self, kind: Kind, text: &str, (old, new): (Option<u32>, Option<u32>), file: usize) {
        let text = text.replace('\t', "    ");
        self.widest = self.widest.max(text.chars().count());
        self.lines.push(Line {
            kind,
            text,
            old,
            new,
            file,
            differs: None,
        });
    }

    /// Finds what changed within lines that were replaced one for one.
    fn compare(&mut self) {
        let mut at = 0;
        while at < self.lines.len() {
            let run = |from: usize, kind: Kind| {
                let rest = &self.lines[from..];
                rest.iter().take_while(|l| l.kind == kind).count()
            };
            let gone = run(at, Kind::Removed);
            if gone == 0 {
                at += 1;
                continue;
            }
            let came = run(at + gone, Kind::Added);
            for i in 0..gone.min(came) {
                let (a, b) = (&self.lines[at + i].text, &self.lines[at + gone + i].text);
                if let Some((x, y)) = differing(a, b) {
                    self.lines[at + i].differs = Some(x);
                    self.lines[at + gone + i].differs = Some(y);
                }
            }
            at += gone + came;
        }
    }
}

/// `(41, 43)` of `@@ -41,9 +43,12 @@`.
fn places(line: &str) -> (u32, u32) {
    let of = |sign: char| {
        let from = line.split(' ').find_map(|w| w.strip_prefix(sign));
        let n = from.and_then(|w| w.split(',').next()?.parse().ok());
        n.unwrap_or(1)
    };
    (of('-'), of('+'))
}

/// The parts between what two lines begin and end with alike, if they have enough in common.
fn differing(a: &str, b: &str) -> Option<(Range<usize>, Range<usize>)> {
    let same = |x: &(char, char)| x.0 == x.1;
    let front: usize = a
        .chars()
        .zip(b.chars())
        .take_while(same)
        .map(|x| x.0.len_utf8())
        .sum();
    let (x, y) = (&a[front..], &b[front..]);
    let back: usize = x
        .chars()
        .rev()
        .zip(y.chars().rev())
        .take_while(same)
        .map(|x| x.0.len_utf8())
        .sum();
    let alike = a[..front].trim().len() + a[a.len() - back..].trim().len();
    let (x, y) = (front..a.len() - back, front..b.len() - back);
    let fits = alike * 3 >= a.trim().len().min(b.trim().len()) && alike > 0;
    (fits && (x.len() + y.len()) > 0).then_some((x, y))
}

/// Where a line of the diff stands: in the file as it is now, unless it is gone from it.
pub fn spot_of(file: &str, line: &Line) -> Option<Spot> {
    let (side, line) = match line.kind {
        Kind::Removed => (Side::Old, line.old?),
        Kind::Same | Kind::Added => (Side::New, line.new?),
        _ => return None,
    };
    Some(Spot {
        file: file.to_owned(),
        side,
        line,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_is_taken_apart() {
        let c = Changes::read(
            "diff --git a/x.rs b/x.rs\nindex 1..2 100644\n--- a/x.rs\n+++ b/x.rs\n@@ -4,3 +4,3 @@ fn a()\n same\n-let v = pick(a);\n+let v = take(a);\n+\tmore\n end\ndiff --git a/y b/y\nnew file mode 100644\n@@ -0,0 +1 @@\n+one\n\\ No newline at end of file\n",
        );
        let shown: Vec<_> = c
            .lines
            .iter()
            .map(|l| (l.kind, l.text.as_str(), l.old, l.new))
            .collect();
        use Kind::{Added, File, Place, Removed, Said, Same};
        assert_eq!(
            shown,
            [
                (File, "x.rs", None, None),
                (Place, "@@ -4,3 +4,3 @@ fn a()", None, None),
                (Same, "same", Some(4), Some(4)),
                (Removed, "let v = pick(a);", Some(5), None),
                (Added, "let v = take(a);", None, Some(5)),
                (Added, "    more", None, Some(6)),
                (Same, "end", Some(6), Some(7)),
                (File, "y", None, None),
                (Said, "new file mode 100644", None, None),
                (Place, "@@ -0,0 +1 @@", None, None),
                (Added, "one", None, Some(1)),
                (Said, "No newline at end of file", None, None),
            ]
        );
        assert_eq!(
            (c.lines[3].differs.clone(), c.lines[4].differs.clone()),
            (Some(8..12), Some(8..12))
        );
        assert_eq!((c.add(), c.del()), (3, 1));
    }

    #[test]
    fn lines_with_nothing_in_common_are_left_alone() {
        assert_eq!(differing("one", "two"), None);
        assert_eq!(differing("aé b", "aè b"), Some((1..3, 1..3)));
    }
}
