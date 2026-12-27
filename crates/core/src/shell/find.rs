//! What the tests of `find` say about a file: whether its name may be printed.

use super::parse::MOST_DEPTH;
use super::places::patterned;
use super::search::{Given, may, surely};

/// Tests and settings that take the next word.
const VALUED: [&str; 26] = [
    "-amin",
    "-atime",
    "-cmin",
    "-ctime",
    "-group",
    "-iname",
    "-inum",
    "-ipath",
    "-iregex",
    "-links",
    "-maxdepth",
    "-mindepth",
    "-mmin",
    "-mtime",
    "-name",
    "-newer",
    "-newermt",
    "-path",
    "-perm",
    "-printf",
    "-regex",
    "-regextype",
    "-size",
    "-type",
    "-user",
    "-wholename",
];

/// An expression of `find`.
#[derive(Debug)]
enum Test {
    /// `-name PATTERN` and the like.
    Has(String, String),
    /// Something that isn't known from here.
    Some,
    Always(bool),
    Print,
    Prune,
    Not(Box<Test>),
    And(Vec<Test>),
    Or(Vec<Test>),
}

/// Where `find` looks, and what for.
pub(super) struct Find {
    pub places: Vec<String>,
    /// `None` where nobody can tell.
    test: Option<Test>,
    most: usize,
    prunes: bool,
    prints: bool,
    pub follow: bool,
    /// How many brackets and `!` stand around the test that is being read.
    deep: usize,
}

/// What is asked about.
struct Entry<'a> {
    path: Option<String>,
    name: Option<&'a str>,
    kind: char,
}

impl Find {
    pub fn read(words: &[Given<'_>]) -> Self {
        let has = |t: &str| words.iter().any(|w| w.text == t);
        let mut f = Self {
            places: Vec::new(),
            test: None,
            most: usize::MAX,
            // Folders come after what is in them.
            prunes: !has("-depth"),
            prints: ["-print", "-print0", "-printf", "-ls"]
                .iter()
                .any(|p| has(p)),
            follow: has("-L") || has("-follow"),
            deep: 0,
        };
        let begins = |t: &str| t.starts_with('-') || matches!(t, "(" | ")" | "!" | ",");
        let at = words
            .iter()
            .position(|w| begins(w.text) && !matches!(w.text, "-H" | "-L" | "-P"));
        let (places, tests) = words.split_at(at.unwrap_or(words.len()));
        let named = places.iter().filter(|w| !begins(w.text));
        f.places = named.map(|w| w.text.to_owned()).collect();
        let mut rest: Vec<&str> = tests.iter().rev().map(|w| w.text).collect();
        let test = f.or(&mut rest);
        // Some take a place behind the tests too, unless it is the value of one.
        if !rest.is_empty() {
            if f.places.is_empty() {
                f.places.push(".".to_owned());
            }
            let more = rest.iter().filter(|w| !begins(w));
            f.places.extend(more.map(|w| (*w).to_owned()));
        }
        // The shell may have made more or less of a word.
        let clear =
            rest.is_empty() && !words.iter().any(|w| w.open) && !tests.iter().any(|w| w.many);
        f.test = test.filter(|_| clear);
        f
    }

    /// Not with a `,`: what is printed then isn't what the tests say.
    fn or(&mut self, rest: &mut Vec<&str>) -> Option<Test> {
        self.row(rest, &["-o", "-or"], Self::and).map(Test::Or)
    }

    fn row(
        &mut self,
        rest: &mut Vec<&str>,
        between: &[&str],
        one: fn(&mut Self, &mut Vec<&str>) -> Option<Test>,
    ) -> Option<Vec<Test>> {
        let mut out = vec![one(self, rest)?];
        while rest.last().is_some_and(|w| between.contains(w)) {
            rest.pop();
            out.push(one(self, rest)?);
        }
        Some(out)
    }

    fn and(&mut self, rest: &mut Vec<&str>) -> Option<Test> {
        let mut out = Vec::new();
        while let Some(w) = rest.last() {
            match *w {
                ")" | "," | "-o" | "-or" => break,
                "-a" | "-and" => _ = rest.pop(),
                _ => out.push(self.one(rest)?),
            }
        }
        Some(Test::And(out))
    }

    /// What `read` makes of the words within a bracket or behind a `!`. Too deep nobody can tell.
    fn within(
        &mut self,
        rest: &mut Vec<&str>,
        read: fn(&mut Self, &mut Vec<&str>) -> Option<Test>,
    ) -> Option<Test> {
        self.deep += 1;
        if self.deep > MOST_DEPTH {
            return None;
        }
        let test = read(self, rest)?;
        self.deep -= 1;
        Some(test)
    }

    fn one(&mut self, rest: &mut Vec<&str>) -> Option<Test> {
        let w = rest.pop()?;
        let value = if VALUED.contains(&w) { rest.pop()? } else { "" };
        Some(match w {
            "(" => {
                let t = self.within(rest, Self::or)?;
                (rest.pop()? == ")").then_some(t)?
            }
            "!" | "-not" => Test::Not(Box::new(self.within(rest, Self::one)?)),
            "-name" | "-iname" | "-path" | "-ipath" | "-wholename" | "-type" => {
                Test::Has(w.to_owned(), value.to_owned())
            }
            "-maxdepth" => {
                self.most = self.most.min(value.parse().ok()?);
                Test::Always(true)
            }
            "-print" | "-print0" | "-printf" | "-ls" => Test::Print,
            "-prune" => Test::Prune,
            "-false" => Test::Always(false),
            // Only settings.
            "-daystart" | "-depth" | "-follow" | "-mindepth" | "-mount" | "-regextype"
            | "-xdev" => Test::Always(true),
            w if !w.starts_with('-') => {
                rest.push(w);
                return None;
            }
            // An option in the middle.
            "-H" | "-L" | "-P" => return None,
            _ => Test::Some,
        })
    }

    /// Whether it may print what is at `rest` from the place `named`, which is a link or a file.
    pub fn prints(&self, named: &str, rest: &str, link: bool) -> bool {
        let Some(test) = &self.test else { return true };
        let path = |at: &str| match (named, at) {
            _ if patterned(named) || named.contains(['$', '~']) => None,
            ("", "") => Some(".".to_owned()),
            ("", at) => Some(format!("./{at}")),
            (n, "") => Some(n.to_owned()),
            (n, at) if n.ends_with('/') => Some(format!("{n}{at}")),
            (n, at) => Some(format!("{n}/{at}")),
        };
        let name = |at: &str| at.rsplit('/').next().unwrap_or_default().to_owned();
        if rest.split('/').count() > self.most {
            return false;
        }
        // A folder that it doesn't go into, where it starts included.
        let folders = std::iter::once(0).chain(rest.match_indices('/').map(|(i, _)| i));
        for at in folders.map(|i| &rest[..i]) {
            let own = path(at);
            let name = match at {
                "" => own.as_deref().map(|p| name(p.trim_end_matches('/'))),
                at => Some(name(at)),
            };
            let e = Entry {
                path: own,
                name: name.as_deref(),
                kind: 'd',
            };
            if self.prunes && self.judge(test, &e, true).pruned {
                return false;
            }
        }
        let e = Entry {
            path: path(rest),
            name: Some(&name(rest)),
            kind: match (link, self.follow) {
                (true, false) => 'l',
                (true, true) => '?',
                _ => 'f',
            },
        };
        let j = self.judge(test, &e, true);
        if self.prints {
            j.printed
        } else {
            j.is != Some(false)
        }
    }

    /// Goes through a test as `find` does. `sure` says that it comes that far in any case.
    fn judge(&self, test: &Test, e: &Entry<'_>, sure: bool) -> Judged {
        let mut out = Judged {
            is: Some(true),
            printed: false,
            pruned: false,
        };
        match test {
            Test::Some => out.is = None,
            Test::Always(is) => out.is = Some(*is),
            Test::Print => out.printed = true,
            Test::Prune => out.pruned = sure,
            Test::Has(what, p) => out.is = has(what, p, e),
            Test::Not(t) => {
                out = self.judge(t, e, sure);
                out.is = out.is.map(|is| !is);
            }
            Test::And(all) => out.row(self, all, e, sure, true),
            Test::Or(all) => out.row(self, all, e, sure, false),
        }
        out
    }
}

/// What a test makes of a file.
struct Judged {
    /// `None` is one that nobody can tell.
    is: Option<bool>,
    /// Its name may have been printed.
    printed: bool,
    /// It is a folder that isn't gone into, for sure.
    pruned: bool,
}

impl Judged {
    /// Goes through `all` as long as each is `on`.
    fn row(&mut self, f: &Find, all: &[Test], e: &Entry<'_>, mut sure: bool, on: bool) {
        let mut open = false;
        for t in all {
            let j = f.judge(t, e, sure);
            self.printed |= j.printed;
            self.pruned |= j.pruned;
            match j.is {
                Some(is) if is != on => {
                    self.is = Some(is);
                    return;
                }
                Some(_) => {}
                None => (sure, open) = (false, true),
            }
        }
        self.is = (!open).then_some(on);
    }
}

fn has(what: &str, p: &str, e: &Entry<'_>) -> Option<bool> {
    let fold = what.starts_with("-i");
    let text = match what {
        "-type" => {
            let known = e.kind != '?' && p.split(',').all(|k| k.len() == 1);
            return known.then(|| p.contains(e.kind));
        }
        "-name" | "-iname" => e.name?.to_owned(),
        _ => e.path.clone()?,
    };
    let low = |t: &str| if fold { t.to_lowercase() } else { t.to_owned() };
    if !may(p, &text) {
        Some(false)
    } else {
        surely(&low(p), &low(&text)).then_some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_printed_or_not() {
        let prints = |s: &str, rest: &str| {
            let words: Vec<_> = s.split_whitespace().collect();
            let words: Vec<_> = words
                .iter()
                .map(|text| Given {
                    text,
                    open: false,
                    many: false,
                })
                .collect();
            let f = Find::read(&words);
            f.prints(f.places.first().map_or("", String::as_str), rest, false)
        };
        for s in [
            "",
            ".",
            ". -type f",
            ". ! ( -name a -name *.rs )",
            ". -name *.rs , -type f",
            ". -print -name *.rs",
            ". -name *.rs -o -type f",
            ". ( -name *.rs -o -name .e* ) -print",
            ". -name .[a-e]nv",
            ". -iname .ENV",
            ". -newer x",
            ". -name a -newer x -o -type f",
            ". -newer x -name a -prune -o -print",
            ". -newer x -prune -o -print",
            ". -path ./a -depth -prune -o -print",
            ". -path a -prune -o -print",
            ". -type d -o -print",
            ". -name *.rs b",
            "a* -path a/.env -prune -o -print",
            ". -regex .*x",
            ". ! -name .env -o -print",
            ". -false -o -type f",
            ". -name .env -print -false",
        ] {
            assert!(prints(s, "a/.env"), "{s}");
        }
        for s in [
            ". -name *.rs",
            ". -type d",
            ". -maxdepth 1",
            ". ! -name .env",
            ". -not -name .e*",
            ". -type f ! -name .env -newer x",
            ". ( -name *.rs -o -name *.md )",
            ". -path ./a -prune -o -print",
            ". -name a -prune -o -type f -print",
            ". -not -path ./a/*",
            ". -name .* -prune -o -print",
            ". -type f -name *.rs -o -name *.md -type f",
            "b -path b/a -prune -o -print",
        ] {
            assert!(!prints(s, "a/.env"), "{s}");
        }
        // Nobody can tell what is nested without an end.
        for (open, close) in [("( ", " )"), ("! ", ""), ("-not ( ", " )")] {
            let nested = |n| format!(". {}-name *.rs{}", open.repeat(n), close.repeat(n));
            assert!(!prints(&nested(2), "a/.env") && prints(&nested(20_000), "a/.env"));
        }
    }
}
