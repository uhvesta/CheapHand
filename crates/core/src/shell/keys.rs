//! Files of the project that keys and passwords are kept in, like `.env`, and which of them a
//! search would show. A search that shows none runs without a question; one that would is given
//! back with their names, for the model to leave them out.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::places::{Places, patterned};
use crate::glob::fits;

/// Most entries of a project that are looked at.
const MOST_SEEN: usize = 50_000;
/// Folders full of what others wrote, or of what was built. Nobody puts a key there.
const OTHERS: [&str; 8] = [
    ".git",
    ".venv",
    "__pycache__",
    "bazel-out",
    "dist-newstyle",
    "node_modules",
    "target",
    "vendor",
];
/// Names to go by where there is too much to look at.
const USUAL: [&str; 7] = [
    ".env",
    ".env.local",
    ".npmrc",
    "credentials.json",
    "id_ed25519",
    "id_rsa",
    "server.pem",
];

/// Such a file, as a path from the folder that is searched.
type Found = Rc<Vec<PathBuf>>;

/// What was found, for as long as one command is looked at.
#[derive(Default)]
pub(super) struct Keys {
    seen: RefCell<HashMap<PathBuf, Found>>,
    /// Those that would have been shown.
    shown: RefCell<Vec<String>>,
}

impl Keys {
    fn below(&self, places: &Places<'_>, dir: &Path) -> Found {
        if let Some(f) = self.seen.borrow().get(dir) {
            return f.clone();
        }
        let (mut out, mut left) = (Vec::new(), MOST_SEEN);
        look(places, dir, Path::new(""), &mut out, &mut left);
        if left == 0 {
            out.extend(USUAL.iter().map(PathBuf::from));
        }
        let found = Rc::new(out);
        self.seen.borrow_mut().insert(dir.to_owned(), found.clone());
        found
    }

    /// Whether what `args` have a search look through holds such a file that isn't left out.
    pub fn shows(&self, places: &Places<'_>, how: &How, words: &[&str]) -> bool {
        let mut args = how.parse(words);
        // A word that names no path is a version of the project, and that has all of them.
        args.rules.retain(
            |r| !matches!(r, Rule::Only(p) if how.paths && !patterned(p) && !places.is_there(p)),
        );
        let mut any = false;
        for (named, dir) in places.searched(&args.places) {
            let all = self.below(places, &dir);
            let mut lines = all.iter().filter(|k| {
                let rest = k.to_string_lossy();
                how.takes(&args, &rest) && (!how.tracked || places.tracks(&dir.join(k)))
            });
            let mut shown = self.shown.borrow_mut();
            for k in lines.by_ref().take(5) {
                any = true;
                let k = Path::new(&named).join(k).to_string_lossy().into_owned();
                if !shown.contains(&k) {
                    shown.push(k);
                }
            }
        }
        any
    }

    pub fn take(&self) -> Vec<String> {
        self.shown.take()
    }
}

fn look(places: &Places<'_>, dir: &Path, rest: &Path, out: &mut Vec<PathBuf>, left: &mut usize) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        *left = left.saturating_sub(1);
        if *left == 0 {
            return;
        }
        let name = e.file_name();
        let at = rest.join(&name);
        match e.file_type() {
            Ok(k) if k.is_dir() => {
                if !OTHERS.iter().any(|o| name == *o) {
                    look(places, &e.path(), &at, out, left);
                }
            }
            Ok(k) if k.is_file() && places.is_key(&e.path()) => out.push(at),
            _ => {}
        }
    }
}

/// How a program is told where to look, and what to leave out.
pub(super) struct How {
    /// Letters of options, and long ones, with the next word for their value.
    valued: &'static str,
    long: &'static [&'static str],
    /// The first word is what it looks for, unless one of these options brings it.
    brought: Option<(&'static str, &'static [&'static str])>,
    /// Options that say which files to take, and which to leave out.
    only: &'static [&'static str],
    without: &'static [&'static str],
    without_dir: &'static [&'static str],
    /// A `!` before a pattern leaves out what fits.
    bang: bool,
    /// Names with a dot in front are left out, but for these options.
    hides: Option<(&'static str, &'static [&'static str])>,
    /// It goes only by what Git has.
    tracked: bool,
    /// Words after `--` or the first may be patterns of paths.
    paths: bool,
}

pub(super) const GREP: How = How {
    valued: "ABCDdefm",
    long: &[
        "--after-context",
        "--before-context",
        "--context",
        "--directories",
        "--devices",
        "--regexp",
        "--file",
        "--max-count",
        "--label",
        "--binary-files",
        "--include",
        "--exclude",
        "--exclude-dir",
        "--exclude-from",
        "--group-separator",
    ],
    brought: Some(("ef", &["--regexp", "--file"])),
    only: &["--include"],
    without: &["--exclude"],
    without_dir: &["--exclude-dir"],
    bang: false,
    hides: None,
    tracked: false,
    paths: false,
};

pub(super) const RG: How = How {
    valued: "ABCEMTdefgjmrt",
    long: &[
        "--after-context",
        "--before-context",
        "--context",
        "--regexp",
        "--file",
        "--max-count",
        "--max-depth",
        "--max-columns",
        "--glob",
        "--iglob",
        "--type",
        "--type-not",
        "--threads",
        "--replace",
        "--sort",
        "--sortr",
        "--encoding",
        "--color",
        "--colors",
        "--ignore-file",
        "--max-filesize",
    ],
    brought: Some(("ef", &["--regexp", "--file", "--files"])),
    only: &["--glob", "--iglob", "-g"],
    without: &[],
    without_dir: &[],
    bang: true,
    hides: Some((".u", &["--hidden", "--unrestricted"])),
    tracked: false,
    paths: false,
};

pub(super) const DIFF: How = How {
    valued: "xXIFUCWSL",
    long: &["--exclude"],
    brought: None,
    only: &[],
    without: &["--exclude", "-x"],
    without_dir: &["--exclude", "-x"],
    bang: false,
    hides: None,
    tracked: false,
    paths: false,
};

pub(super) const FIND_NAMES: How = How {
    valued: "",
    long: &[],
    brought: None,
    only: &["-name", "-iname"],
    without: &[],
    without_dir: &[],
    bang: false,
    hides: None,
    tracked: false,
    paths: false,
};

pub(super) const LS: How = How {
    valued: "",
    long: &[],
    brought: None,
    only: &[],
    without: &[],
    without_dir: &[],
    bang: false,
    hides: Some(("aAHu", &["--all", "--almost-all", "--hidden"])),
    tracked: false,
    paths: false,
};

pub(super) const FD: How = How {
    valued: "dEetxXcSjo",
    long: &["--exclude", "--extension", "--type", "--max-depth"],
    brought: Some(("", &[])),
    ..LS
};

pub(super) const GIT_GREP: How = How {
    valued: "ABCefm",
    long: &["--max-depth", "--max-count"],
    brought: Some(("ef", &[])),
    only: &[],
    without: &[],
    without_dir: &[],
    bang: false,
    hides: None,
    tracked: true,
    paths: true,
};

pub(super) const GIT_NAMES: How = How {
    valued: "x",
    long: &[],
    brought: None,
    tracked: true,
    ..GIT_GREP
};

/// Files that Git doesn't have, among others.
pub(super) const GIT_OTHERS: How = How {
    tracked: false,
    ..GIT_NAMES
};

#[derive(Debug, PartialEq, Eq)]
enum Rule {
    Only(String),
    Without(String),
    WithoutDir(String),
}

#[derive(Debug, Default)]
struct Args {
    /// Where it looks; nowhere named is where it is.
    places: Vec<String>,
    rules: Vec<Rule>,
    /// It takes names with a dot in front too.
    hidden: bool,
}

impl How {
    fn parse(&self, words: &[&str]) -> Args {
        let mut out = Args::default();
        let mut brought = self.brought.is_none();
        let mut plain = Vec::new();
        let mut rest = words.iter();
        let (mut end, mut not, mut either) = (false, false, false);
        while let Some(w) = rest.next() {
            if end || !w.starts_with('-') || *w == "-" {
                // `!` of find turns round what comes next.
                if self.is_find() && matches!(*w, "!" | "(" | ")") {
                    not |= *w == "!";
                } else {
                    plain.push(*w);
                }
                continue;
            }
            if *w == "--" {
                end = true;
                continue;
            }
            if self.is_find() {
                match *w {
                    "-not" => not = true,
                    "-o" | "-or" => either = true,
                    "-name" | "-iname" => {
                        let v = rest.next().copied().unwrap_or_default();
                        if !std::mem::take(&mut not) {
                            out.rules.push(Rule::Only(v.to_lowercase()));
                        }
                    }
                    // What follows any other test is no place, and changes nothing for the worse.
                    _ => {
                        if let Some(v) = rest.clone().next()
                            && !v.starts_with(['-', '!', '(', ')', '\\'])
                        {
                            rest.next();
                        }
                        not = false;
                    }
                }
                continue;
            }
            // `--name=value`, `--name value`, `-nVALUE`, `-n VALUE`, and letters in a row.
            let (name, value) = if w.starts_with("--") {
                let (n, v) = w.split_once('=').map_or((*w, None), |(n, v)| (n, Some(v)));
                let v = if self.long.contains(&n) {
                    v.or_else(|| rest.next().copied())
                } else {
                    v
                };
                (n.to_owned(), v)
            } else {
                match w[1..]
                    .char_indices()
                    .find(|(_, c)| self.valued.contains(*c))
                {
                    Some((i, c)) => {
                        let v = &w[1 + i + c.len_utf8()..];
                        let v = (!v.is_empty()).then_some(v);
                        (format!("-{c}"), v.or_else(|| rest.next().copied()))
                    }
                    None => ((*w).to_owned(), None),
                }
            };
            let n = name.as_str();
            if let Some((letters, long)) = self.brought {
                brought |= long.contains(&n) || letters.chars().any(|c| n == format!("-{c}"));
            }
            if let Some((letters, long)) = self.hides {
                let row = !w.starts_with("--") && w.contains(|c| letters.contains(c));
                out.hidden |= row || long.contains(&n);
            }
            let Some(v) = value else { continue };
            if let Some(v) = v.strip_prefix('!').filter(|_| self.bang) {
                if self.only.contains(&n) {
                    out.rules.push(Rule::Without(v.to_owned()));
                }
            } else if self.only.contains(&n) {
                out.rules.push(Rule::Only(v.to_owned()));
            } else {
                // One option may leave out both files and folders.
                if self.without_dir.contains(&n) {
                    out.rules.push(Rule::WithoutDir(v.to_owned()));
                }
                if self.without.contains(&n) {
                    out.rules.push(Rule::Without(v.to_owned()));
                }
            }
        }
        if either {
            // Nobody follows what may be instead of what.
            out.rules.clear();
        }
        let skip = usize::from(!brought).min(plain.len());
        for p in &plain[skip..] {
            if self.paths {
                let not = [":!", ":^", ":(exclude)"];
                if let Some(v) = not.iter().find_map(|n| p.strip_prefix(n)) {
                    out.rules.push(Rule::Without(v.to_owned()));
                } else {
                    out.rules.push(Rule::Only((*p).to_owned()));
                }
            } else {
                out.places.push((*p).to_owned());
            }
        }
        out
    }

    fn is_find(&self) -> bool {
        self.only.contains(&"-name")
    }

    /// Whether the file `rest`, a path from the folder that is searched, is looked at. In doubt it is.
    fn takes(&self, args: &Args, rest: &str) -> bool {
        let name = rest.rsplit('/').next().unwrap_or(rest);
        // One that asks for more than a `*` counts for as much as it may fit when it lets a file
        // in, and for nothing when it leaves one out.
        let lets = |p: &str| {
            let p = p.trim_start_matches("./");
            let deep = p.contains('/') || self.paths;
            let loose = loosen(p);
            let within = || {
                let p = p.trim_end_matches('/');
                !patterned(p)
                    && (p == "." || rest.strip_prefix(p).is_some_and(|r| r.starts_with('/')))
            };
            fits(&loose, name) || (deep && (fits(&loose, rest) || within()))
                || (self.is_find() && fits(&loose, &name.to_lowercase()))
                // `**/x` and `{a,b}`.
                || loose.contains("**") || p.contains('{')
        };
        let clear = |p: &str| !p.contains(['?', '[', '{', '\\']);
        let bars = |p: &str| {
            clear(p)
                && if p.contains('/') || self.paths {
                    fits(p, rest)
                } else {
                    fits(p, name)
                }
        };
        let dir = |p: &str| {
            let p = p.trim_end_matches('/');
            clear(p) && rest.split('/').rev().skip(1).any(|d| fits(p, d))
        };
        if args
            .rules
            .iter()
            .any(|r| matches!(r, Rule::WithoutDir(p) if dir(p)))
        {
            return false;
        }
        let mut last = None;
        for r in &args.rules {
            match r {
                // Each test of find has to fit.
                Rule::Only(p) if self.is_find() && !lets(p) => return false,
                Rule::Only(p) if lets(p) => last = Some(true),
                // With paths, what is left out stays out wherever it stands.
                Rule::Without(p) if bars(p) && self.paths => return false,
                Rule::Without(p) if bars(p) => last = Some(false),
                _ => {}
            }
        }
        let only = args.rules.iter().any(|r| matches!(r, Rule::Only(_)));
        let hides =
            self.hides.is_some() && !args.hidden && rest.split('/').any(|p| p.starts_with('.'));
        last.unwrap_or(!only && !hides)
    }
}

/// A pattern as one with only `*` in it, which fits all that the other does.
fn loosen(p: &str) -> String {
    super::places::loosen(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(how: &How, words: &str, file: &str) -> bool {
        let words: Vec<&str> = words.split(' ').filter(|w| !w.is_empty()).collect();
        !how.takes(&how.parse(&words), file)
    }

    #[test]
    fn what_is_left_out_is_not_looked_at() {
        for (how, words, file) in [
            (&GREP, "-rn x --exclude=.env", "a/.env"),
            (&GREP, "-rn --exclude .env* x src", ".env.local"),
            (&GREP, "-rn x --include=*.rs", ".env"),
            (&GREP, "-rn x --exclude-dir=conf", "a/conf/id_rsa"),
            (&RG, "x", ".env"),
            (&RG, "-u x -g !*.pem", "a/b.pem"),
            (&RG, "x -g *.rs", "conf/id_rsa"),
            (&DIFF, "-r a b -x .env", "c/.env"),
            (&FIND_NAMES, ". -name *.rs -type f", ".env"),
            (&FIND_NAMES, "src -type f -maxdepth 3 -name *.rs", ".env"),
            (&GIT_GREP, "x -- src", "conf/id_rsa"),
            (&GIT_GREP, "-n x :!.env", ".env"),
            (&GIT_NAMES, "*.rs", ".env"),
        ] {
            assert!(left(how, words, file), "{words} {file}");
        }
        for (how, words, file) in [
            (&GREP, "-rn x", ".env"),
            (&GREP, "-rn x --exclude=.env", ".env.local"),
            (&GREP, "-rn x --exclude=.en[a-c]", ".env"),
            (&GREP, "-rn x --exclude=.env --include=.env", ".env"),
            (&GREP, "-rn x --include=.e*", ".env"),
            (&GREP, "-rn -e --exclude=.env", ".env"),
            (&GREP, "-rn x -- --exclude=.env", ".env"),
            (&GREP, "-rn x --exclude-dir=.env", ".env"),
            (&RG, "x", "conf/id_rsa"),
            (&RG, "--hidden x", ".env"),
            (&RG, "-uu x", ".env"),
            (&RG, "-n. x", ".env"),
            (&RG, "x -g .env", ".env"),
            (&RG, "x -g !.env -g .env", ".env"),
            (&RG, "x -g {.env,a}", ".env"),
            (&FIND_NAMES, ". -type f", ".env"),
            (&FIND_NAMES, ". ! -name *.rs", ".env"),
            (&FIND_NAMES, ". -not -name *.rs", ".env"),
            (&FIND_NAMES, ". -name *.rs -o -type f", ".env"),
            (&FIND_NAMES, ". -name .[a-e]*", ".env"),
            (&GIT_GREP, "x", ".env"),
            (&GIT_GREP, "x -- conf", "conf/id_rsa"),
            (&GIT_NAMES, "", ".env"),
        ] {
            assert!(!left(how, words, file), "{words} {file}");
        }
    }
}
