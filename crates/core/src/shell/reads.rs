//! Commands that only look.
//!
//! The lists here name what is known to only read, option by option. Whatever isn't on them is
//! asked about, so a program, an option or a way to write something that nobody thought of is a
//! question too many and never a change that nobody saw.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::edits::{resolve, sed_script};
use super::keys::{Keys, Look, Shown, What};
use super::places::{Places, finds_secrets, is_file, patterned, sensitive, spelled};
use super::search::{Given, Search, Tool};
use super::specs::Ask;
use super::{Script, Simple, Word, moves};

/// Programs that can only read and print, whatever words they are given.
const ANYHOW: [&str; 36] = [
    "basename",
    "cat",
    "cksum",
    "cmp",
    "column",
    "comm",
    "cut",
    "df",
    "diff",
    "dirname",
    "du",
    "echo",
    "egrep",
    "expand",
    "expr",
    "false",
    "fgrep",
    "fold",
    "grep",
    "head",
    "hexdump",
    "ls",
    "md5sum",
    "nl",
    "od",
    "paste",
    "readlink",
    "realpath",
    "rev",
    "sha1sum",
    "sha256sum",
    "shasum",
    "stat",
    "tac",
    "true",
    "wc",
];

/// Programs that tell only names, sizes and the like, and nothing of what is in a file.
const NAMES_ONLY: [&str; 34] = [
    "[",
    "arch",
    "basename",
    "cd",
    "cksum",
    "date",
    "df",
    "dirname",
    "expr",
    "fd",
    "file",
    "find",
    "free",
    "gh",
    "groups",
    "hostname",
    "id",
    "ls",
    "md5sum",
    "nproc",
    "printenv",
    "printf",
    "ps",
    "pwd",
    "readlink",
    "realpath",
    "seq",
    "sha1sum",
    "sha256sum",
    "sleep",
    "stat",
    "test",
    "tree",
    "type",
];

/// The options of a program that can do more with others.
struct Options {
    name: &'static str,
    /// Letters that stand alone.
    alone: &'static str,
    /// Letters that take a value.
    valued: &'static str,
    /// Long options, by their whole name.
    long: &'static [&'static str],
    /// How many other words it may have.
    most: usize,
}

const KNOWN: [Options; 21] = [
    Options {
        name: "arch",
        alone: "",
        valued: "",
        long: &[],
        most: 0,
    },
    Options {
        name: "fd",
        alone: "HIsigaplLFu01",
        valued: "eEtdj",
        long: &[
            "absolute-path",
            "exclude",
            "extension",
            "follow",
            "full-path",
            "glob",
            "hidden",
            "max-depth",
            "no-ignore",
            "type",
        ],
        most: MANY,
    },
    Options {
        name: "file",
        alone: "bhikL0",
        valued: "",
        long: &["brief", "mime", "mime-type", "mime-encoding"],
        most: MANY,
    },
    Options {
        name: "free",
        alone: "bkmghtw",
        valued: "",
        long: &[],
        most: 0,
    },
    Options {
        name: "groups",
        alone: "",
        valued: "",
        long: &[],
        most: 0,
    },
    Options {
        name: "hostname",
        alone: "",
        valued: "",
        long: &[],
        most: 0,
    },
    Options {
        name: "id",
        alone: "ugnrG",
        valued: "",
        long: &[],
        most: 1,
    },
    Options {
        name: "nproc",
        alone: "",
        valued: "",
        long: &["all"],
        most: 0,
    },
    Options {
        name: "pwd",
        alone: "LP",
        valued: "",
        long: &[],
        most: 0,
    },
    Options {
        name: "rg",
        alone: "abciFhHIlLnNoPpqsSuUvVwx0.",
        valued: "ABCdeEfgjmMrtT",
        long: &[
            "after-context",
            "before-context",
            "case-sensitive",
            "color",
            "column",
            "context",
            "count",
            "count-matches",
            "files",
            "files-with-matches",
            "files-without-match",
            "fixed-strings",
            "follow",
            "glob",
            "heading",
            "hidden",
            "iglob",
            "ignore-case",
            "invert-match",
            "json",
            "line-number",
            "max-columns",
            "max-count",
            "max-depth",
            "multiline",
            "multiline-dotall",
            "no-filename",
            "no-heading",
            "no-ignore",
            "no-ignore-vcs",
            "no-line-number",
            "no-messages",
            "only-matching",
            "passthru",
            "pcre2",
            "pretty",
            "quiet",
            "regexp",
            "replace",
            "smart-case",
            "sort",
            "sortr",
            "stats",
            "text",
            "trim",
            "type",
            "type-list",
            "type-not",
            "unrestricted",
            "vimgrep",
            "with-filename",
            "word-regexp",
        ],
        most: MANY,
    },
    Options {
        name: "seq",
        alone: "w",
        valued: "sf",
        long: &[],
        most: 3,
    },
    Options {
        name: "sleep",
        alone: "",
        valued: "",
        long: &[],
        most: 1,
    },
    Options {
        name: "sort",
        alone: "bdfghiMnRrVcCmsuz",
        valued: "kt",
        long: &[
            "check",
            "field-separator",
            "general-numeric-sort",
            "human-numeric-sort",
            "ignore-case",
            "key",
            "numeric-sort",
            "reverse",
            "stable",
            "unique",
            "version-sort",
            "zero-terminated",
        ],
        most: MANY,
    },
    // Not `-f`, which waits for more.
    Options {
        name: "tail",
        alone: "qvz0123456789",
        valued: "nc",
        long: &["bytes", "lines", "quiet", "silent", "verbose"],
        most: MANY,
    },
    Options {
        name: "tr",
        alone: "cCdst",
        valued: "",
        long: &["complement", "delete", "squeeze-repeats"],
        most: 2,
    },
    Options {
        name: "tree",
        alone: "adfghilnpqrstuCDFJSv",
        valued: "ILP",
        long: &[
            "dirsfirst",
            "du",
            "filelimit",
            "gitignore",
            "noreport",
            "prune",
        ],
        most: MANY,
    },
    Options {
        name: "type",
        alone: "aptP",
        valued: "",
        long: &[],
        most: MANY,
    },
    Options {
        name: "uname",
        alone: "amnoprsv",
        valued: "",
        long: &["all"],
        most: 0,
    },
    // A second name is written to.
    Options {
        name: "uniq",
        alone: "cdDiuz",
        valued: "fsw",
        long: &["count", "ignore-case", "repeated", "unique"],
        most: 1,
    },
    Options {
        name: "which",
        alone: "a",
        valued: "",
        long: &[],
        most: MANY,
    },
    Options {
        name: "whoami",
        alone: "",
        valued: "",
        long: &[],
        most: 0,
    },
];
const MANY: usize = usize::MAX;

/// Programs whose version is all that is asked of them, with the files of a project that say which
/// one runs. Not those that run a script the project names even then, or fetch another version of
/// themselves, as `yarn`, `pnpm` and `bazel` do.
const VERSIONED: [(&str, &[&str]); 23] = [
    ("bash", &[]),
    ("bun", &[]),
    ("cargo", &TOOLCHAIN),
    ("clang", &[]),
    ("cmake", &[]),
    ("deno", &[]),
    ("docker", &[]),
    ("gcc", &[]),
    ("gh", &[]),
    ("git", &[]),
    ("go", &["go.mod", "go.work"]),
    ("java", &[]),
    ("jj", &[]),
    ("kubectl", &[]),
    ("make", &[]),
    ("node", &[]),
    ("npm", &[]),
    ("php", &[]),
    ("pip", &[]),
    ("python", &[]),
    ("python3", &[]),
    ("ruby", &[]),
    ("rustc", &TOOLCHAIN),
];
const TOOLCHAIN: [&str; 2] = ["rust-toolchain", "rust-toolchain.toml"];
/// A list of versions that some have in front of every program. It can name a folder to run from.
const TOOLS: [&str; 1] = [".tool-versions"];
/// What the shell does itself, whatever programs there are.
const BUILT_IN: [&str; 9] = [
    "[", "cd", "command", "echo", "false", "printf", "pwd", "test", "true",
];
/// What `find` may be asked, none of which runs or changes anything.
const FIND: [&str; 47] = [
    "-H",
    "-L",
    "-P",
    "-a",
    "-amin",
    "-and",
    "-atime",
    "-cmin",
    "-ctime",
    "-daystart",
    "-depth",
    "-empty",
    "-executable",
    "-false",
    "-follow",
    "-group",
    "-iname",
    "-inum",
    "-ipath",
    "-iregex",
    "-links",
    "-ls",
    "-maxdepth",
    "-mindepth",
    "-mmin",
    "-mount",
    "-mtime",
    "-name",
    "-newer",
    "-newermt",
    "-not",
    "-o",
    "-or",
    "-path",
    "-perm",
    "-print",
    "-print0",
    "-printf",
    "-prune",
    "-quit",
    "-readable",
    "-regex",
    "-regextype",
    "-size",
    "-type",
    "-user",
    "-xdev",
];
/// Variables that can be given a value without changing what runs, and what they may hold is only
/// a name.
const SETTABLE: [&str; 9] = [
    "CLICOLOR",
    "COLUMNS",
    "FORCE_COLOR",
    "LANG",
    "LC_ALL",
    "LINES",
    "NO_COLOR",
    "TERM",
    "TZ",
];
/// Variables whose value is no secret.
const SHOWABLE: [&str; 12] = [
    "EDITOR", "HOME", "HOSTNAME", "LANG", "LC_ALL", "LOGNAME", "PATH", "PWD", "SHELL", "TERM",
    "TMPDIR", "USER",
];
fn secret(w: &Word) -> bool {
    if w.spares {
        return false;
    }
    let mut without = w.text.clone();
    for v in w.vars.iter().rev() {
        without.replace_range(v.at.clone(), "");
    }
    let each = |t: &String| sensitive(t) || (patterned(t) && finds_secrets(t));
    let braces = || spelled(&w.text).is_none_or(|all| all.iter().any(each));
    sensitive(&w.text) || sensitive(&without) || (w.glob && each(&w.text)) || (w.braces && braces())
}

/// Whether the command looks into other sessions. What it looks for there is no place.
fn is_look(c: &Simple) -> bool {
    let is = |n: usize, t: &str| c.words.get(n).is_some_and(|w| w.plain() && w.text == t);
    is(0, "cheaphand") && is(1, "sessions") && (is(2, "find") || is(2, "read"))
}

/// Whether the script names such a place, also where quotes hide it from who only looks at its text.
pub(crate) fn names_secrets(s: &Script, text: &str) -> bool {
    let mut text = text.to_owned();
    let words = s.commands.iter().flat_map(|c| {
        let all = is_look(c);
        c.words.iter().skip(1).filter(move |w| w.spares || all)
    });
    let mut left: Vec<&Word> = words.collect();
    // `*` would take a part of the others away.
    left.sort_by_key(|w| std::cmp::Reverse(w.text.len()));
    for w in left {
        // Whatever else names it is a word of its own.
        let what = w
            .text
            .trim_start_matches(|c| !matches!(c, '=' | '!' | '^' | ')'));
        text = text.replace(what.get(1..).unwrap_or(&w.text), "");
    }
    sensitive(&text)
        || s.commands.iter().any(|c| {
            (!is_look(c) && c.words.iter().any(secret))
                || c.redirects.iter().any(|r| secret(&r.target))
                || c.assigns.iter().any(|(_, v)| secret(v))
        })
        || s.loops.iter().any(|(_, l)| l.iter().any(secret))
}

/// Where a script runs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Here<'a> {
    pub cwd: &'a Path,
    /// The project, or a folder in it. It is another one than that where a chat is about a project
    /// that it doesn't work in.
    pub about: &'a Path,
    /// The user's folder, and cheaphand's.
    pub home: &'a Path,
    pub own: &'a Path,
    /// Where programs are looked for: what `PATH` holds.
    pub path: &'a str,
    /// The file with options for every `rg`, or nothing.
    pub ripgreprc: &'a str,
    pub look: &'a Look,
    /// The user has said that what is in the project may run.
    pub trusted: bool,
}

/// Whether everything in the script only reads.
pub(crate) fn only_reads(s: &Script, here: Here<'_>) -> bool {
    let r = Reader::of(s, here);
    r.settled() && !s.commands.is_empty() && s.commands.iter().all(|c| r.command(c))
}

/// The same, but wherever that is, places with secrets included, and what nobody can tell.
pub(crate) fn only_looks(s: &Script, here: Here<'_>) -> bool {
    let r = Reader {
        anywhere: true,
        ..Reader::of(s, here)
    };
    r.settled() && !s.commands.is_empty() && s.commands.iter().all(|c| r.command(c))
}

/// Whether the words after `cheaphand` leave something for the user, and no more: a change to be
/// reviewed, or drafts under its session.
fn sends(words: &[&str]) -> bool {
    if matches!(words, ["intents", "lay", "-"]) {
        return true;
    }
    let Some((&"review", mut rest)) = words.split_first() else {
        return false;
    };
    while let Some((first, more)) = rest.split_first() {
        let name = first.split_once('=').map_or(*first, |n| n.0);
        if !matches!(name, "--title" | "--body" | "--base") {
            return false;
        }
        rest = if first.contains('=') {
            more
        } else {
            more.get(1..).unwrap_or_default()
        };
    }
    true
}

/// Whether a program of this name with these arguments looks into other sessions, which is all that
/// it does then.
fn looks(name: &str, args: &[Arg]) -> bool {
    let is = |a: &Arg, words: &[&str]| !a.any && !a.many && words.contains(&a.text.as_str());
    let at = |i: usize, words: &[&str]| args.get(i).is_some_and(|a| is(a, words));
    // The program itself takes none that change something here, whatever a variable holds.
    let option =
        |t: &str| t.starts_with('-') && !t.starts_with("-n") && !matches!(t, "--" | "--all");
    name == "cheaphand"
        && at(0, &["sessions"])
        && at(1, &["find", "read"])
        && !args.iter().any(|a| option(&a.text))
}

/// Whether the command seems to look into other sessions, also where a shell in it does.
pub(crate) fn looks_elsewhere(command: &str) -> bool {
    seems(command, "sessions", &["find", "read"])
}

/// Whether the command seems to do that, or to lay out sessions with what they are for.
pub(crate) fn reaches_others(command: &str) -> bool {
    looks_elsewhere(command) || seems(command, "intents", &["lay"])
}

fn seems(command: &str, what: &str, does: &[&str]) -> bool {
    let bare = command.replace("\\\n", " ").replace(['"', '\'', '\\'], "");
    let words: Vec<&str> = bare.split_whitespace().collect();
    let is = |w: &str| w.rsplit(['/', '(', '`', ';', '|', '&']).next() == Some("cheaphand");
    words
        .windows(3)
        .any(|w| is(w[0]) && w[1] == what && does.contains(&w[2]))
}

/// The files with keys that the script would show or search though it names none.
pub(crate) fn keys_shown(s: &Script, here: Here<'_>) -> Shown {
    let r = Reader::of(s, here);
    if r.finds_its_way() {
        for c in &s.commands {
            r.words(c);
        }
    }
    r.keys.take()
}

/// A word of a command with its variables filled in.
#[derive(Debug, Clone)]
struct Arg {
    text: String,
    /// It as the shell writes it out: more than one where it has braces.
    spelled: Vec<String>,
    /// It may name a file that nobody can tell from here.
    unknown: bool,
    /// Some of it is in quotes.
    quoted: bool,
    /// It says what is left out.
    spares: bool,
    /// It could turn out as any text, or as several words.
    any: bool,
    /// The same, but not where it is only a pattern or braces.
    open: bool,
    /// It holds a pattern, so it may be several names.
    many: bool,
}

/// How often the words of one command may differ before nobody follows any more.
const MOST_WAYS: usize = 64;

/// How often a script may go to another folder.
const MOST_MOVES: usize = 6;

/// Judges the commands of a script by what the rest of it does.
pub(crate) struct Reader<'a> {
    script: &'a Script,
    here: Here<'a>,
    /// What the script gives its variables; `None` where that is only known when it runs.
    values: BTreeMap<&'a str, Option<Vec<&'a Word>>>,
    /// All of that as it is written.
    given: BTreeMap<&'a str, Vec<&'a Word>>,
    /// Every variable it sets is one that nothing goes by.
    harmless: bool,
    /// Folders it goes to.
    folders: Vec<&'a Word>,
    /// Nobody can tell where it goes.
    lost: bool,
    places: Places<'a>,
    /// Places with secrets are no matter here.
    anywhere: bool,
    keys: Keys<'a>,
}

impl<'a> Reader<'a> {
    pub fn of(script: &'a Script, here: Here<'a>) -> Self {
        let mut r = Self {
            script,
            here,
            values: BTreeMap::new(),
            given: BTreeMap::new(),
            harmless: true,
            folders: Vec::new(),
            lost: false,
            places: Places::of(here, &[], false),
            anywhere: false,
            keys: Keys::new(here.look),
        };
        for (name, words) in &script.loops {
            r.harmless &= own_name(name);
            for w in words {
                r.bind(name, w, true);
            }
        }
        let mut odd = false;
        for c in &script.commands {
            for (name, value) in c.assigns.iter().filter(|(n, _)| own_name(n)) {
                r.bind(name, value, false);
            }
            match &c.words[..] {
                [first, to] if first.text == "cd" => r.folders.push(to),
                // Nobody looks where these go.
                _ => odd |= moves(c).is_some(),
            }
        }
        let plain = |f: &&Word| match &f.vars[..] {
            [] => true,
            [v] => matches!(v.name.as_str(), "HOME" | "PWD") && v.at.start == 0,
            _ => false,
        };
        r.lost = odd || r.folders.len() > MOST_MOVES || !r.folders.iter().all(plain);
        if !r.folders.is_empty() && !r.lost {
            let names: Vec<&str> = r.folders.iter().map(|f| f.text.as_str()).collect();
            r.places = Places::of(here, &names, script.goes_first && names.len() == 1);
        }
        r
    }

    fn bind(&mut self, name: &'a str, w: &'a Word, patterns: bool) {
        let clear = !w.dynamic
            && (patterns || !w.glob)
            && w.text
                .chars()
                .all(|c| c.is_alphanumeric() || " _./,:=@%+-*?[]!^".contains(c));
        self.given.entry(name).or_default().push(w);
        let values = self.values.entry(name).or_insert_with(|| Some(Vec::new()));
        match values {
            Some(v) if clear => v.push(w),
            _ => *values = None,
        }
    }

    /// Nothing in the script stays open, and nothing it sets says what runs.
    pub fn settled(&self) -> bool {
        self.finds_its_way() && !self.script.loose
    }

    /// The same, but it may take its time.
    pub fn understood(&self) -> bool {
        !self.script.opaque && self.harmless
    }

    /// It is known where it goes too.
    pub fn finds_its_way(&self) -> bool {
        self.understood() && !self.lost
    }

    /// Whether `c`, a command of the script, only reads.
    pub fn command(&self, c: &Simple) -> bool {
        self.quiet(c) && self.variables(c) && self.words(c)
    }

    /// It writes no file by way of the shell, and reads none that it shouldn't.
    fn quiet(&self, c: &Simple) -> bool {
        let null = |w: &Word| w.plain() && w.text == "/dev/null";
        c.redirects.iter().all(|r| !r.writes || null(&r.target)) && self.takes(c)
    }

    /// What it reads by way of the shell are files, and none that is asked about.
    pub fn takes(&self, c: &Simple) -> bool {
        c.redirects.iter().filter(|r| !r.writes).all(|r| {
            self.ways(std::slice::from_ref(&r.target)).is_some_and(|w| {
                w.iter()
                    .flatten()
                    .all(|a| !a.any && a.reads_file() && !self.shows(a))
            })
        })
    }

    /// The variables it sets change nothing for what runs then.
    pub fn variables(&self, c: &Simple) -> bool {
        c.assigns.iter().all(|(name, v)| {
            // Whatever it turns out as, no program goes by it, and what stands in it is judged itself.
            if own_name(name) && c.words.is_empty() {
                return true;
            }
            if v.dynamic {
                return false;
            }
            match name.as_str() {
                "PAGER" | "GIT_PAGER" => matches!(v.text.as_str(), "cat" | ""),
                n if SETTABLE.contains(&n) => {
                    let fine = |c: char| {
                        c.is_ascii_alphanumeric() || "_.@:+-".contains(c) || (n == "TZ" && c == '/')
                    };
                    v.text.chars().all(fine)
                }
                // In front of a command it would be handed on.
                _ => false,
            }
        })
    }

    /// Whether what the command does by its words is only to read, whatever its variables hold.
    pub fn words(&self, c: &Simple) -> bool {
        let Some(first) = c.words.first() else {
            return true;
        };
        if !first.plain() {
            return false;
        }
        let mut words = Cow::Borrowed(&c.words[..]);
        if is_look(c) {
            words.to_mut().retain(|w| !w.plain() || !secret(w));
        }
        self.ways(&words)
            .is_some_and(|ways| ways.iter().all(|args| self.reads(args, c)))
    }

    /// The words with each value that their variables may have.
    fn ways(&self, words: &[Word]) -> Option<Vec<Vec<Arg>>> {
        let mut names: Vec<&str> = Vec::new();
        for v in words.iter().flat_map(|w| &w.vars) {
            if !names.contains(&v.name.as_str()) {
                names.push(&v.name);
            }
        }
        let mut ways: Vec<BTreeMap<&str, Option<&Word>>> = vec![BTreeMap::new()];
        for name in names {
            let values: Vec<Option<&Word>> = match self.values.get(name) {
                Some(Some(v)) => v.iter().map(|w| Some(*w)).collect(),
                Some(None) => vec![None],
                None if SHOWABLE.contains(&name) => continue,
                None if own_name(name) => vec![None],
                None => return None,
            };
            if ways.len() * values.len().max(1) > MOST_WAYS {
                return None;
            }
            ways = ways
                .iter()
                .flat_map(|w| {
                    values.iter().map(|v| {
                        let mut w = w.clone();
                        w.insert(name, *v);
                        w
                    })
                })
                .collect();
        }
        ways.iter()
            .map(|way| words.iter().map(|w| self.fill(w, way)).collect())
            .collect()
    }

    /// The word with its variables filled in, or `None` if that is a place that is asked about.
    fn fill(&self, w: &Word, way: &BTreeMap<&str, Option<&Word>>) -> Option<Arg> {
        let mut text = w.text.clone();
        let (mut any, mut open) = (w.runs, w.runs);
        let mut many = w.glob || w.braces;
        // Behind the name of a folder that nobody knows from here there may be a file with keys.
        let ends = |after: &str| {
            let end = after.contains('/').then(|| after.replace(['"', '\''], ""));
            end.is_some_and(|e| self.keys.ends(&self.places, &e))
        };
        // Behind a folder of the project a name from a list of its files is one of them.
        let behind = |before: &str, after: &str| {
            !before.contains('$')
                && !after.contains("..")
                && self.places.stays(before)
                && (self.anywhere || !ends(after))
        };
        let mut unknown = w.text.split_once("$(…)").is_some_and(|(before, after)| {
            !(behind(before, after) && w.from.iter().all(|f| self.lists(f)))
        });
        for v in w.vars.iter().rev() {
            match way.get(v.name.as_str()) {
                // What the user's own environment says.
                None => {
                    many |= !v.quoted;
                    let user = matches!(v.name.as_str(), "USER" | "LOGNAME");
                    let (before, after) = (&text[..v.at.start], &text[v.at.end..]);
                    let first = before.is_empty() || before.ends_with('=');
                    let clear = match v.name.as_str() {
                        "HOME" | "PWD" => first && (after.is_empty() || after.starts_with('/')),
                        "TMPDIR" => first && !after.contains(".."),
                        _ => user || !text.contains('/'),
                    };
                    unknown |= !clear;
                    if user {
                        text.replace_range(v.at.clone(), &self.places.user());
                    }
                }
                Some(None) => {
                    (any, open) = (true, true);
                    unknown |= self.given.get(v.name.as_str()).is_some_and(|given| {
                        !(behind(&text[..v.at.start], &text[v.at.end..])
                            && given.iter().all(|w| self.listed(w)))
                    });
                }
                Some(Some(value)) => {
                    text.replace_range(v.at.clone(), &value.text);
                    // Names that a pattern finds may hold blanks, and the shell looks for a pattern
                    // in a value too, also where that was in quotes.
                    let pattern = value.glob || patterned(&value.text);
                    let splits = !v.quoted && value.text.contains(' ');
                    any |= (pattern && !v.quoted) || splits;
                    open |= (pattern && !v.quoted) || splits;
                    many |= pattern;
                    unknown |= splits;
                }
            }
        }
        // Names that begin as somebody else likes may look like options.
        let bare = text.strip_prefix('-').unwrap_or(&text);
        any |= (many && bare.starts_with(['*', '?', '['])) || w.braces;
        let spelled = if w.braces {
            // Quotes and variables have a part in what braces do.
            let clear = !w.quoted && w.vars.is_empty();
            spelled(&text).filter(|_| clear || self.anywhere)
        } else {
            Some(vec![text.clone()])
        }?;
        let secret = spelled.iter().any(|t| {
            sensitive(t)
                || (many && finds_secrets(t))
                || self
                    .folders
                    .iter()
                    .any(|f| sensitive(&format!("{}/{t}", f.text)))
        });
        (!secret || self.anywhere || w.spares).then_some(Arg {
            spares: w.spares,
            text,
            spelled,
            unknown,
            quoted: w.quoted,
            any,
            open,
            many,
        })
    }

    /// Whether the word is a row of numbers, or names that a list of the project's files has.
    fn listed(&self, w: &Word) -> bool {
        let row = |t: &str| {
            let t = t.strip_prefix('{').and_then(|t| t.strip_suffix('}'));
            t.and_then(|t| t.split_once(".."))
                .is_some_and(|(a, b)| number(a) && number(b))
        };
        row(&w.text)
            || (w.text == "$(…)" && !w.from.is_empty() && w.from.iter().all(|f| self.lists(f)))
    }

    /// Whether all that these commands say are names of files in the project, or numbers.
    fn lists(&self, which: &Range<usize>) -> bool {
        let commands = self.script.commands.get(which.clone()).unwrap_or_default();
        !commands.is_empty()
            && commands.iter().all(|c| {
                let still = c.words.iter().all(|w| w.vars.is_empty() && !w.runs)
                    && c.assigns.is_empty()
                    && !c.given
                    && !c.errors
                    && c.redirects.iter().all(|r| r.writes);
                still
                    && self
                        .ways(&c.words)
                        .is_some_and(|w| w.iter().all(|args| self.names(args, c.input.is_some())))
            })
    }

    /// What a program gets for `args`.
    fn given<'b>(&self, args: &'b [Arg]) -> Vec<Given<'b>> {
        let mut out = Vec::new();
        for a in args {
            // A file may have the name of an option with a pattern in it.
            let named = a.many && a.text.starts_with('-') && self.places.is_there(&a.text);
            out.extend(a.spelled.iter().map(|text| Given {
                text,
                open: a.open || named,
                many: a.many,
            }));
        }
        out
    }

    /// The same for `rg`, which also goes by a file of the user's.
    fn given_rg<'b>(&self, args: &'b [Arg], rc: &'b str) -> Vec<Given<'b>> {
        let lines = rc.lines().map(str::trim);
        let own = lines.filter(|l| !l.is_empty() && !l.starts_with('#'));
        let own = own.map(|text| Given {
            text,
            open: false,
            many: false,
        });
        own.chain(self.given(args)).collect()
    }

    fn ripgreprc(&self) -> String {
        let at = self.here.ripgreprc;
        if at.is_empty() {
            return String::new();
        }
        fs::read_to_string(self.here.cwd.join(at)).unwrap_or_default()
    }

    /// Whether a search that `args` say this to goes through a file of the project with keys.
    fn finds_keys(&self, what: What, args: &[Arg]) -> bool {
        if self.anywhere {
            return false;
        }
        let rc = self.ripgreprc();
        let words = match what {
            What::Search(Tool::Rg) => self.given_rg(args, &rc),
            _ => self.given(args),
        };
        self.keys.shows(&self.places, what, &words)
    }

    /// Whether the command that `args` are tells names of files and nothing else, or picks some of
    /// those it is `fed`.
    fn names(&self, args: &[Arg], fed: bool) -> bool {
        let Some((first, args)) = args.split_first() else {
            return false;
        };
        let texts: Vec<&str> = args.iter().map(|a| a.text.as_str()).collect();
        // A link in a project that nobody vouches for may lead anywhere.
        let follow = !self.here.trusted;
        let within = |all: &[Arg]| {
            let word = |a: &&Arg| !(a.spares || a.text.starts_with('-'));
            !self.places.holds(".", false, follow)
                && !all
                    .iter()
                    .filter(word)
                    .any(|a| self.places.holds(&a.text, a.many, follow))
        };
        match first.text.as_str() {
            "find" => {
                !texts.iter().any(|t| matches!(*t, "-printf" | "-ls"))
                    && within(args)
                    && !self.finds_keys(What::Find, args)
            }
            "fd" => within(args) && !self.finds_keys(What::Search(Tool::Fd), args),
            "ls" => within(args) && !self.finds_keys(What::Search(Tool::Ls), args),
            "rg" => {
                names_files(&texts, "liInwFxvsuHSU.", "gteT")
                    && within(args)
                    && !self.finds_keys(What::Search(Tool::Rg), args)
            }
            "grep" | "egrep" | "fgrep" if names_files(&texts, "lLrRiInwFExvsP", "e") => {
                within(args)
                    && !(recursive(&texts) && self.finds_keys(What::Search(Tool::Grep), args))
            }
            "git" => match texts.split_first() {
                Some((&"ls-files", rest)) => {
                    !rest.iter().any(|t| t.starts_with("--format"))
                        && within(&[])
                        && !self.finds_keys(What::Git(Ask::Files), &args[1..])
                }
                Some((&"diff", rest)) => {
                    rest.contains(&"--name-only")
                        && rest.iter().filter(|t| t.starts_with('-')).all(|t| {
                            matches!(*t, "--name-only" | "--cached" | "--staged" | "--")
                                || t.starts_with("--diff-filter=")
                        })
                        && within(&[])
                        && !self.finds_keys(What::Git(Ask::Changes), &args[1..])
                }
                Some((&"grep", rest)) => {
                    names_files(rest, "lLiInwFEvP", "e")
                        && within(&[])
                        && !self.finds_keys(What::Git(Ask::Grep), &args[1..])
                }
                Some((&"rev-parse", rest)) => rest == ["--show-toplevel"],
                _ => false,
            },
            "seq" => texts.iter().all(|t| number(t)),
            "which" => !texts.iter().any(|t| t.starts_with('-')),
            "command" => texts.first() == Some(&"-v"),
            // From here on only what picks lines, as they are.
            "sort" | "uniq" => fed && picks(&texts, "urnVfd", 0),
            "head" | "tail" => fed && picks(&texts, "n", 0),
            "tr" => fed && texts == ["\\n", "\\0"],
            "grep" | "egrep" | "fgrep" => fed && picks(&texts, "vEFiwxP", 1),
            _ => false,
        }
    }

    /// Whether `a`, a word of a command that prints what is in files, leads to one that is asked
    /// about or to one that nobody can tell.
    fn shows(&self, a: &Arg) -> bool {
        // What says to leave out `x` may be the name of a file, too.
        if self.anywhere || (a.spares && !self.places.is_there(&a.text)) {
            return false;
        }
        let leads = |t: &str| {
            // In quotes it is no folder of a user.
            let text = a.quoted && t.starts_with('~') && !t.contains('/');
            !text && self.places.leads(t, a.many)
        };
        a.unknown
            || a.spelled.iter().any(|t| {
                // `-fFILE` and `--file=FILE`.
                let value = t.split_once('=').map(|(_, v)| v);
                let short = t.get(2..).filter(|_| !t.starts_with("--"));
                leads(t) || (t.starts_with('-') && [value, short].into_iter().flatten().any(leads))
            })
    }

    /// Whether what `c` does would still be only to read after files of the project have changed, and
    /// `moved` links with them.
    pub fn holds_after(&self, c: &Simple, moved: bool) -> bool {
        let name = c.words.first().map_or("", |w| w.text.as_str());
        let blind = NAMES_ONLY.contains(&name) || name == "echo";
        (!moved || blind && c.redirects.iter().all(|r| r.writes))
            && (BUILT_IN.contains(&name) || !self.places.may_stand_in())
    }

    /// Whether `to` is in cheaphand's own folder, which nothing changes without a question.
    pub fn is_own(&self, to: &Path) -> bool {
        self.places.is_own(to)
    }

    /// Whether a copy of what `w` names, a word without variables, would show a place with secrets.
    pub fn gives_away(&self, w: &Word, deep: bool) -> bool {
        self.places.leads(&w.text, w.glob) || (deep && self.places.holds(&w.text, w.glob, false))
    }

    /// Whether the program `name` would show what is in a place with secrets. `fed` says that a pipe
    /// leads to it.
    fn opens(&self, name: &str, args: &[Arg], fed: bool) -> bool {
        if self.anywhere || NAMES_ONLY.contains(&name) {
            return false;
        }
        if args.iter().any(|a| self.shows(a)) {
            return true;
        }
        let has = |long: &[&str], short: &[char]| {
            args.iter().any(|a| {
                let t = a.text.as_str();
                let long = long.iter().any(|l| t.starts_with(l));
                // A file may have the name of an option.
                (!self.here.trusted && a.any && a.many)
                    || long
                    || (t.starts_with('-') && !t.starts_with("--") && t.contains(short))
            })
        };
        let grep = matches!(name, "grep" | "egrep" | "fgrep");
        let rc = self.ripgreprc();
        // Where `rg` is told no place, it reads what it is fed.
        let rg = (name == "rg").then(|| Search::read(Tool::Rg, &self.given_rg(args, &rc)));
        let fed = fed && rg.as_ref().is_some_and(|s| s.places.is_empty());
        let is = |sub: &str| args.iter().any(|a| a.text == sub);
        let (deep, follow) = match name {
            "rg" => (true, rg.is_some_and(|s| s.follow)),
            "diff" => (true, true),
            "git" => (is("diff") || is("--no-index"), false),
            _ if grep => (
                has(&["--r", "--d"], &['r', 'R', 'd']),
                has(&["--d"], &['R']),
            ),
            _ => (false, false),
        };
        let seeks = match name {
            "rg" => (!fed).then_some((What::Search(Tool::Rg), args)),
            "diff" => Some((What::Search(Tool::Diff), args)),
            "git" => args
                .iter()
                .position(|a| matches!(a.text.as_str(), "grep" | "diff"))
                .and_then(|i| {
                    let rest = &args[i + 1..];
                    let what = if args[i].text == "grep" {
                        What::Git(Ask::Grep)
                    } else {
                        What::Folders
                    };
                    (args[i].text == "grep" || self.compares_folders(rest)).then_some((what, rest))
                }),
            _ if grep && deep => Some((What::Search(Tool::Grep), args)),
            _ => None,
        };
        if seeks.is_some_and(|(what, args)| self.finds_keys(what, args)) {
            return true;
        }
        if !deep {
            return false;
        }
        // The first word may be the pattern and no folder, unless an option brings that or the shell
        // makes more than one of it.
        let brought = has(&["--reg", "--f"], &['e', 'f']);
        let others = args
            .iter()
            .filter(|a| !a.text.starts_with('-') && !a.spares)
            .enumerate()
            .filter(|(i, a)| *i > 0 || brought || a.many || !(grep || name == "rg"))
            .map(|(_, a)| a);
        let here = (grep || name == "rg") && !fed;
        (here && self.places.holds(".", false, follow))
            || others
                .flat_map(|a| a.spelled.iter().map(move |t| (t, a.many)))
                .any(|(t, many)| self.places.holds(t, many, follow))
    }

    /// Whether `git diff` with these words holds two folders against each other, as `diff -r` does,
    /// whatever Git has of them.
    fn compares_folders(&self, args: &[Arg]) -> bool {
        let words: Vec<_> = args.iter().filter(|a| !a.text.starts_with('-')).collect();
        let elsewhere = || {
            !self.places.project().join(".git").exists()
                || words
                    .iter()
                    .any(|a| self.places.is_outside(&a.text, a.many))
        };
        args.iter().any(|a| a.text == "--no-index") || (words.len() > 1 && elsewhere())
    }

    /// Whether `name` is the program that the user has, and none of the project's.
    fn usual(&self, name: &str) -> bool {
        BUILT_IN.contains(&name)
            || !(self.places.stands_in(name)
                || !self.here.trusted && self.places.told(&TOOLS, "path:"))
    }

    /// Whether the version of `name` can be asked without that running something of the project's.
    fn tells_version(&self, name: &str) -> bool {
        let known = VERSIONED.iter().find(|(n, _)| *n == name);
        known.is_some_and(|(_, files)| {
            self.here.trusted || !(self.places.told(files, "") || self.places.told(&TOOLS, ""))
        })
    }

    fn reads(&self, args: &[Arg], c: &Simple) -> bool {
        let Some((first, mut args)) = args.split_first() else {
            return true;
        };
        let mut name = first.text.as_str();
        // What only wraps another command.
        while let "timeout" | "time" | "command" | "nice" | "builtin" = name {
            if name == "command"
                && let [o, rest @ ..] = args
                && matches!(o.text.as_str(), "-v" | "-V")
            {
                return rest.iter().all(|a| !a.any);
            }
            if name == "timeout" {
                let [t, rest @ ..] = args else { return false };
                let number = t.text.trim_end_matches(['s', 'm', 'h']);
                if t.any || number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
                    return false;
                }
                args = rest;
            }
            let [n, rest @ ..] = args else { return false };
            if n.any || n.many || n.text.starts_with('-') {
                return false;
            }
            (name, args) = (&n.text, rest);
        }
        if matches!(name, "echo" | "true" | "false") {
            return true;
        }
        // `command cd` goes there like `cd`, where nobody looked for it.
        if name == "cd" && first.text != "cd" {
            return false;
        }
        // Its words name no file.
        if looks(name, args) {
            return self.usual(name);
        }
        if !args.iter().all(Arg::reads_file) || !self.usual(name) {
            return false;
        }
        // Something else may take the place of what the pipe brings.
        let fed = c.input.is_some() && !c.given && c.redirects.iter().all(|r| r.writes);
        if name != "xargs" && self.opens(name, args, fed) {
            return false;
        }
        if ANYHOW.contains(&name) {
            return names_no_list(name, args);
        }
        if name == "printf" {
            // Only its format can do more than print.
            return args
                .first()
                .is_some_and(|f| !f.any && !f.many && prints(&f.text));
        }
        if args.iter().any(|a| a.any) {
            return false;
        }
        if let [only] = args
            && (only.text == "--version"
                || (matches!(name, "go" | "docker" | "kubectl") && only.text == "version")
                || (matches!(name, "cargo" | "rustc") && only.text == "-V")
                || (matches!(name, "node" | "npm") && only.text == "-v"))
        {
            return self.tells_version(name);
        }
        if let Some(o) = KNOWN.iter().find(|o| o.name == name) {
            return o.fit(args);
        }
        let texts: Vec<&str> = args.iter().map(|a| a.text.as_str()).collect();
        match name {
            "[" | "test" => compares(&texts),
            "cd" => {
                let whole = |t: &str| t.starts_with('/') && t.trim_matches(['/', '.']).is_empty();
                matches!(texts[..], [to] if !to.starts_with('-') && !whole(to) && !args[0].many)
            }
            "date" => tells_time(&texts),
            "ps" => matches!(
                texts[..],
                [] | ["aux" | "auxww" | "auxf" | "-ef" | "-e" | "-A" | "-aux"] | ["-p", _]
            ),
            "printenv" => matches!(texts[..], [one] if SHOWABLE.contains(&one)),
            "find" => texts
                .iter()
                .all(|a| !a.starts_with('-') || FIND.contains(a) || number(a)),
            "sed" => sed_prints(&texts),
            "jq" => jq_reads(&texts),
            "xargs" => self.xargs_reads(args, c),
            "git" => self.may_ask_git() && git_reads(args),
            // It only shows the user what is changed, and what they are told of it.
            "cheaphand" => sends(&texts),
            "gh" => gh_reads(&texts),
            _ => false,
        }
    }

    /// `xargs` with a command that only reads, whatever names it gets, and names that are known.
    fn xargs_reads(&self, args: &[Arg], c: &Simple) -> bool {
        let Some((mark, [first, rest @ ..])) = xargs_runs(args) else {
            return false;
        };
        let name = first.text.as_str();
        if !first.many && looks(name, rest) {
            return self.usual(name);
        }
        if first.many || !ANYHOW.contains(&name) || !self.usual(name) || !names_no_list(name, rest)
        {
            return false;
        }
        if self.anywhere || NAMES_ONLY.contains(&name) || matches!(name, "echo" | "true" | "false")
        {
            return true;
        }
        let named = !c.given
            && c.redirects.iter().all(|r| r.writes)
            && c.input.as_ref().is_some_and(|i| self.lists(i));
        // `{}` in the middle of a word.
        let filled = rest.iter().all(|a| {
            let at = mark.and_then(|m| a.text.split_once(m));
            at.is_none_or(|(before, after)| {
                let ends = after.contains('/') && self.keys.ends(&self.places, after);
                !after.contains("..") && self.places.stays(before) && !ends
            })
        });
        // What it is fed may be folders, and is in the project.
        let more = Arg {
            text: ".".to_owned(),
            spelled: vec![".".to_owned()],
            unknown: false,
            quoted: false,
            spares: false,
            any: false,
            open: false,
            many: false,
        };
        let all = [rest, &[more]].concat();
        named && filled && !self.opens(name, &all, true)
    }

    /// Git runs programs that a repository's settings name, so it has to be the one that the
    /// session is about, and that one trusted or without such settings.
    fn may_ask_git(&self) -> bool {
        let own = repository(self.here.about);
        if self.folders.is_empty() && repository(self.here.cwd) != own {
            return false;
        }
        let stays = self.folders.iter().all(|f| {
            !f.dynamic
                && !f.text.starts_with('~')
                && resolve(&self.here.cwd.join(&f.text)).is_some_and(|to| {
                    self.folders.len() == 1 && repository(&to) == own && own.is_some()
                })
        });
        stays && (self.here.trusted || own.is_none_or(|r| tame(&r)))
    }
}

/// A name for a variable that no program goes by, and that no key of the user's is under.
fn own_name(n: &str) -> bool {
    let lower = n.starts_with(|c: char| c.is_ascii_lowercase())
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    // The shell itself and programs that fetch something go by a few.
    (lower && !n.ends_with("_proxy") && !matches!(n, "histchars" | "auto_resume"))
        || (n.len() == 1 && n.starts_with(|c: char| c.is_ascii_uppercase()))
}

fn number(a: &str) -> bool {
    let d = a.trim_start_matches(['-', '+']);
    !d.is_empty() && a.len() - d.len() <= 1 && d.chars().all(|c| c.is_ascii_digit())
}

impl Arg {
    /// It doesn't name one of the files that are really devices, which may wait for ever or hold
    /// what a process keeps to itself.
    fn reads_file(&self) -> bool {
        self.spelled.iter().all(|t| is_file(t, self.many))
    }
}

impl Options {
    fn fit(&self, args: &[Arg]) -> bool {
        let mut others = 0;
        let mut rest = args.iter();
        while let Some(a) = rest.next() {
            let t = a.text.as_str();
            if let Some(long) = t.strip_prefix("--") {
                let name = long.split('=').next().unwrap_or(long);
                if !(long.is_empty() || self.long.contains(&name)) {
                    return false;
                }
                continue;
            }
            let Some(short) = t.strip_prefix('-').filter(|s| !s.is_empty()) else {
                others += if a.many { 2 } else { 1 };
                continue;
            };
            for (i, c) in short.char_indices() {
                if self.valued.contains(c) {
                    // The next word is its value. One that looks like an option is left to a person.
                    if i + c.len_utf8() == short.len()
                        && !rest
                            .next()
                            .is_some_and(|v| !v.text.starts_with('-') || number(&v.text))
                    {
                        return false;
                    }
                    break;
                }
                if !self.alone.contains(c) {
                    return false;
                }
            }
        }
        others <= self.most
    }
}

/// `test` and `[`: only what looks at files, texts and numbers.
fn compares(args: &[&str]) -> bool {
    const FINE: [&str; 26] = [
        "-a", "-b", "-c", "-d", "-e", "-ef", "-eq", "-f", "-g", "-ge", "-gt", "-h", "-L", "-le",
        "-lt", "-n", "-ne", "-nt", "-o", "-ot", "-r", "-s", "-u", "-w", "-x", "-z",
    ];
    args.iter()
        .all(|a| !a.starts_with('-') || FINE.contains(a) || number(a))
}

/// Whether `format`, the first word after `printf`, is no option and only prints.
fn prints(format: &str) -> bool {
    if format.starts_with('-') {
        return false;
    }
    let mut c = format.chars();
    while let Some(x) = c.next() {
        if x != '%' {
            continue;
        }
        let kind = c.find(|c| !(c.is_ascii_digit() || "-+ #.*'".contains(*c)));
        if !kind.is_some_and(|k| "%sdiouxXeEfgGcbq".contains(k)) {
            return false;
        }
    }
    true
}

fn tells_time(args: &[&str]) -> bool {
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        match *a {
            "-u" | "--utc" | "-R" | "-I" | "-Iseconds" | "-Is" => {}
            "-d" | "-r" => {
                if rest.next().is_none_or(|v| v.starts_with('-')) {
                    return false;
                }
            }
            a if a.starts_with('+') || a.starts_with("--date=") => {}
            _ => return false,
        }
    }
    true
}

/// `sed` that prints some lines, or prints them changed.
fn sed_prints(args: &[&str]) -> bool {
    let mut rest = args.iter();
    let (mut scripts, mut names) = (Vec::new(), Vec::new());
    while let Some(a) = rest.next() {
        match *a {
            "-n" | "-E" | "-r" | "-s" | "-z" => {}
            "-e" => match rest.next() {
                Some(s) => scripts.push(*s),
                None => return false,
            },
            a if a.starts_with('-') => return false,
            a => names.push(a),
        }
    }
    if scripts.is_empty() && !names.is_empty() {
        scripts.push(names.remove(0));
    }
    !scripts.is_empty() && scripts.iter().all(|s| sed_script(s))
}

/// Whether a program for `jq` looks at the environment, where keys are, or at other programs.
fn looks_around(program: &str) -> bool {
    program
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|w| matches!(w, "env" | "ENV" | "import" | "include"))
}

/// `jq` that looks at its input and at nothing else.
fn jq_reads(args: &[&str]) -> bool {
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        let long = [
            "--raw-output",
            "--compact-output",
            "--slurp",
            "--null-input",
            "--exit-status",
            "--sort-keys",
        ];
        match *a {
            "--arg" | "--argjson" => {
                if rest.next().is_none() || rest.next().is_none_or(|v| v.starts_with('-')) {
                    return false;
                }
            }
            a if long.contains(&a) => {}
            a if a.starts_with('-') && a.len() > 1 => {
                if !a[1..].chars().all(|c| "rcsnejSCMRa".contains(c)) {
                    return false;
                }
            }
            a if looks_around(a) => return false,
            _ => {}
        }
    }
    true
}

/// The command that `xargs` runs, and the mark in it that names take the place of. `None` if there
/// is an option that isn't known.
fn xargs_runs(args: &[Arg]) -> Option<(Option<&str>, &[Arg])> {
    let is_mark = |t: &&str| !t.is_empty() && t.chars().all(|c| "{}%@_".contains(c));
    let mut mark = None;
    let mut rest = args;
    while let Some(o) = rest.first().filter(|o| o.text.starts_with('-')) {
        rest = match o.text.as_str() {
            "-0" | "-r" | "--null" | "--no-run-if-empty" => &rest[1..],
            "-n" | "-P" | "-L" | "-d" => {
                rest.get(1)
                    .filter(|v| !v.text.starts_with('-') && !v.many)?;
                &rest[2..]
            }
            // What is filled in must not be the command itself.
            "-I" => {
                mark = Some(rest.get(1).map(|v| v.text.as_str()).filter(is_mark)?);
                &rest[2..]
            }
            o if ["-n", "-P", "-L"]
                .iter()
                .any(|n| o.strip_prefix(n).is_some_and(number)) =>
            {
                &rest[1..]
            }
            o => {
                mark = Some(o.strip_prefix("-I").filter(is_mark)?);
                &rest[1..]
            }
        };
    }
    Some((mark, rest))
}

/// Whether `grep` is told to go into folders.
fn recursive(args: &[&str]) -> bool {
    args.iter().any(|t| {
        t.starts_with("--r")
            || t.starts_with("--d")
            || (t.starts_with('-') && !t.starts_with("--") && t.contains(['r', 'R', 'd']))
    })
}

/// Whether `args`, those of `grep` or `rg`, have it name the files that fit and never show a line of
/// them. `alone` and `valued` are the letters that change nothing about that.
fn names_files(args: &[&str], alone: &str, valued: &str) -> bool {
    let (mut names, mut rest) = (false, args.iter());
    while let Some(a) = rest.next() {
        let Some(o) = a.strip_prefix('-').filter(|o| !o.is_empty()) else {
            continue;
        };
        match *a {
            "--files" | "--files-with-matches" | "--files-without-match" => names = true,
            "--" | "--hidden" | "--no-ignore" | "--follow" | "--recursive" | "--ignore-case"
            | "--fixed-strings" | "--word-regexp" => {}
            "--glob" | "--iglob" | "--type" => _ = rest.next(),
            _ if [
                "--glob=",
                "--iglob=",
                "--type=",
                "--include=",
                "--exclude",
                "--regexp=",
            ]
            .iter()
            .any(|l| a.starts_with(l) && a.contains('=')) => {}
            // The next word is its value, and no option whatever it looks like.
            _ if o.len() == 1 && valued.contains(o) => _ = rest.next(),
            _ if o.starts_with(|c| valued.contains(c)) => {}
            _ if o.chars().all(|c| alone.contains(c)) => {
                names |= o.contains(['l', 'L']);
            }
            _ => return false,
        }
    }
    names
}

/// Whether `args`, those of a program that is fed lines, only have it pick some, whole: letters of
/// `alone`, numbers and as many `others`.
fn picks(args: &[&str], alone: &str, others: usize) -> bool {
    let option = |a: &str| {
        let o = a.strip_prefix('-').filter(|o| !o.is_empty());
        o.is_some_and(|o| o.chars().all(|c| c.is_ascii_digit() || alone.contains(c)))
    };
    let rest = args.iter().filter(|a| !option(a));
    if others == 0 {
        return rest.into_iter().all(|a| number(a));
    }
    let rest: Vec<_> = rest.collect();
    rest.len() == others && rest.iter().all(|a| !a.starts_with('-'))
}

/// `wc` and `du` can take a file for a list of names, and say what is in it where it is none.
fn names_no_list(name: &str, args: &[Arg]) -> bool {
    !matches!(name, "wc" | "du") || !args.iter().any(|a| a.text.starts_with("--f"))
}

/// Options of the commands of git that show something. None of them writes a file, runs a program
/// or turns on what the repository's settings would run.
const GIT_LONG: &[&str] = &[
    "abbrev",
    "abbrev-commit",
    "abbrev-ref",
    "absolute-git-dir",
    "after",
    "ahead-behind",
    "all",
    "all-match",
    "always",
    "ancestry-path",
    "and",
    "author",
    "before",
    "binary",
    "branch",
    "branches",
    "break",
    "cached",
    "candidates",
    "check",
    "cherry-mark",
    "cherry-pick",
    "color",
    "color-words",
    "column",
    "committer",
    "contains",
    "count",
    "cumulative",
    "date",
    "date-order",
    "decorate",
    "deleted",
    "deref",
    "diff-algorithm",
    "diff-filter",
    "directory",
    "dirstat",
    "error-unmatch",
    "exact-match",
    "exclude",
    "exclude-standard",
    "exit-code",
    "extended-regexp",
    "files-with-matches",
    "files-without-match",
    "find-copies",
    "find-renames",
    "first-parent",
    "fixed-strings",
    "follow",
    "fork-point",
    "format",
    "full-index",
    "full-name",
    "function-context",
    "git-common-dir",
    "git-dir",
    "graph",
    "grep",
    "hash",
    "heading",
    "heads",
    "histogram",
    "ignore-all-space",
    "ignore-blank-lines",
    "ignore-case",
    "ignore-space-at-eol",
    "ignore-space-change",
    "ignore-submodules",
    "ignored",
    "incremental",
    "invert-grep",
    "is-ancestor",
    "is-bare-repository",
    "is-inside-work-tree",
    "left-right",
    "line-number",
    "line-porcelain",
    "list",
    "long",
    "match",
    "max-count",
    "max-depth",
    "merge-base",
    "merged",
    "merges",
    "minimal",
    "modified",
    "name-only",
    "name-status",
    "no-abbrev",
    "no-abbrev-commit",
    "no-color",
    "no-decorate",
    "no-ext-diff",
    "no-index",
    "no-merged",
    "no-merges",
    "no-notes",
    "no-patch",
    "no-renames",
    "no-textconv",
    "not",
    "numstat",
    "objects",
    "octopus",
    "oneline",
    "or",
    "others",
    "parents",
    "patch",
    "patch-with-stat",
    "patience",
    "perl-regexp",
    "pickaxe-all",
    "pickaxe-regex",
    "points-at",
    "porcelain",
    "pretty",
    "quiet",
    "raw",
    "regexp-ignore-case",
    "relative",
    "relative-date",
    "remotes",
    "reverse",
    "short",
    "shortstat",
    "show-cdup",
    "show-current",
    "show-function",
    "show-prefix",
    "show-stash",
    "show-superproject-working-tree",
    "show-toplevel",
    "since",
    "skip",
    "sort",
    "source",
    "stage",
    "staged",
    "stat",
    "summary",
    "symbolic-full-name",
    "tags",
    "text",
    "topo-order",
    "unified",
    "unmerged",
    "until",
    "untracked",
    "untracked-files",
    "verbose",
    "verify",
    "walk-reflogs",
    "word-diff",
    "word-regexp",
];

fn git_reads(args: &[Arg]) -> bool {
    let mut a = args;
    // Not `-C` or `-c`: another repository or setting may name programs to run.
    while a
        .first()
        .is_some_and(|x| matches!(x.text.as_str(), "--no-pager" | "--no-optional-locks"))
    {
        a = &a[1..];
    }
    let Some((sub, rest)) = a.split_first() else {
        return false;
    };
    // They have a signature checked, by a program that the settings name.
    let signed = |t: &str| {
        // `%+G?` is `%G?` with a new line in front.
        let forms = ["%G", "%+G", "%-G", "% G", "%(signature"];
        forms.iter().any(|f| t.contains(f))
    };
    if rest.iter().any(|a| signed(&a.text)) {
        return false;
    }
    let show = |alone, valued, most| {
        Options {
            name: "git",
            alone,
            valued,
            long: GIT_LONG,
            most,
        }
        .fit(rest)
    };
    let commits = || show("abBcgimpqrstuwzMCRWDXE0123456789", "GLnSUO", MANY);
    let first = rest.first().map(|w| w.text.as_str());
    match sub.text.as_str() {
        "status" => show("sbvuz", "", MANY),
        "log" | "show" | "diff" | "whatchanged" | "rev-list" | "diff-tree" | "diff-index"
        | "range-diff" => commits(),
        "reflog" => first.is_none_or(|f| f == "show" || f.starts_with('-')) && commits(),
        "shortlog" => show("censw", "", MANY),
        "rev-parse" | "ls-files" | "ls-tree" | "describe" | "merge-base" | "name-rev"
        | "for-each-ref" | "show-ref" | "count-objects" | "check-ignore" | "cherry" => {
            show("acdhimoqrstuvz", "", MANY)
        }
        "cat-file" => show("eprst", "", MANY),
        "blame" => show("bceflnpstw0123456789", "LCM", MANY),
        "grep" => show("acEFGhHiIlLnopPqvwWz0123456789", "ABCem", MANY),
        // Another word would be the name of a new one, unless the option asks about it.
        "branch" => {
            let about = ["--list", "--merged", "--no-merged", "--contains"];
            // First, since behind `--format` it would be the value of that.
            let first = rest
                .iter()
                .map(|w| w.text.as_str())
                .find(|t| !matches!(*t, "-a" | "-r" | "-v" | "-vv" | "--all" | "--no-color"));
            let names = first.is_some_and(|f| about.contains(&f));
            show("arv", "", if names { MANY } else { 0 })
        }
        "tag" => {
            let lists = matches!(first, Some("-l" | "--list"));
            show("ln0123456789", "", if lists { MANY } else { 0 })
        }
        "remote" => match first {
            Some("get-url") => rest.len() == 2 && !rest[1].text.starts_with('-'),
            _ => show("v", "", 0),
        },
        "stash" => match first {
            Some("list" | "show") => commits(),
            _ => false,
        },
        "worktree" => first == Some("list") && show("vz", "", 1),
        "config" => match rest {
            // Some of the others hold keys.
            [get, name] => {
                matches!(get.text.as_str(), "--get" | "get" | "--get-all")
                    && ["branch.", "core.", "init.", "remote.", "user."]
                        .iter()
                        .any(|p| name.text.starts_with(p))
            }
            _ => false,
        },
        _ => false,
    }
}

fn gh_reads(args: &[&str]) -> bool {
    let word = |i: usize| args.get(i).copied().unwrap_or_default();
    let known = match word(0) {
        "pr" => matches!(word(1), "view" | "list" | "diff" | "status" | "checks"),
        "issue" => matches!(word(1), "view" | "list" | "status"),
        "release" | "workflow" | "run" | "repo" => matches!(word(1), "view" | "list"),
        "label" => word(1) == "list",
        "search" => true,
        "auth" => return args == ["auth", "status"],
        _ => false,
    };
    // Not `-w`, which opens a browser, nor `--watch`, which waits.
    let long = [
        "assignee",
        "author",
        "base",
        "branch",
        "color",
        "comments",
        "exit-status",
        "head",
        "job",
        "jq",
        "json",
        "label",
        "language",
        "limit",
        "log",
        "log-failed",
        "merged",
        "name-only",
        "owner",
        "patch",
        "repo",
        "required",
        "search",
        "state",
        "template",
        "verbose",
        "workflow",
    ];
    // Another host would be sent what the user signs in with there.
    let elsewhere = |a: &str| match a.split_once("://") {
        Some((_, rest)) => !rest.starts_with("github.com/"),
        None => a.split('/').count() == 3 && !a.starts_with("github.com/"),
    };
    let of = |a: &str, names: [&str; 2]| names.contains(&a);
    let fine = args.iter().enumerate().all(|(i, a)| {
        let before = i.checked_sub(1).map_or("", |i| args[i]);
        let value = a.split_once('=').filter(|(n, _)| n.starts_with("--"));
        let (name, value) = value.unwrap_or((before, a));
        !(of(name, ["--jq", "-q"]) && looks_around(value)
            || of(name, ["--repo", "-R"]) && elsewhere(value)
            || i == 2 && elsewhere(a)
            // Options may stand before it.
            || i > 2
                && elsewhere(a)
                && match word(0) {
                    "search" => false,
                    "repo" => !a.starts_with('-'),
                    _ => a.contains("://"),
                })
    });
    known
        && fine
        && args.iter().all(|a| {
            let l = a
                .strip_prefix("--")
                .map(|l| l.split('=').next().unwrap_or(l));
            match l {
                Some(l) => long.contains(&l),
                None => {
                    !a.starts_with('-')
                        || matches!(
                            *a,
                            "-R" | "-L" | "-s" | "-l" | "-A" | "-S" | "-q" | "-b" | "-c"
                        )
                }
            }
        })
}

/// The nearest folder from `at` upwards that git would take for a repository, by its real name.
pub(super) fn repository(at: &Path) -> Option<PathBuf> {
    let at = at.canonicalize().ok()?;
    let bare = |d: &Path| {
        ["HEAD", "objects", "refs"]
            .iter()
            .all(|n| d.join(n).exists())
    };
    at.ancestors()
        .find(|d| d.join(".git").symlink_metadata().is_ok() || bare(d))
        .map(Path::to_owned)
}

/// Settings that name no program and no other place.
const TAME: [&str; 20] = [
    "branch.",
    "core.abbrev",
    "core.autocrlf",
    "core.bare",
    "core.eol",
    "core.filemode",
    "core.ignorecase",
    "core.logallrefupdates",
    "core.precomposeunicode",
    "core.quotepath",
    "core.repositoryformatversion",
    "core.symlinks",
    "extensions.objectformat",
    "extensions.worktreeconfig",
    "init.defaultbranch",
    "pull.",
    "push.default",
    "user.email",
    "user.name",
    "user.signingkey",
];

/// Whether the repository has nothing that a look at it would run: only settings that are known,
/// no hook for it, and no repository within that has settings of its own.
fn tame(root: &Path) -> bool {
    let link = root.join(".git");
    // A worktree or a submodule: what it goes by is somewhere else.
    if !link.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return false;
    }
    // Of a split index the other half may note one.
    let split = fs::read_dir(&link).map_or(true, |all| {
        let mut names = all.flatten().map(|e| e.file_name());
        names.any(|n| n.as_encoded_bytes().starts_with(b"sharedindex."))
    });
    let quiet = !split
        && !link.join("modules").exists()
        && link.join("commondir").symlink_metadata().is_err()
        && link
            .join("hooks/post-index-change")
            .symlink_metadata()
            .is_err();
    // Mode 160000 is how a repository within is noted.
    let index = match fs::metadata(link.join("index")) {
        Ok(m) if m.len() > 32 << 20 => return false,
        Ok(_) => fs::read(link.join("index")).unwrap_or_else(|_| vec![0, 0, 0xe0, 0]),
        Err(_) => Vec::new(),
    };
    quiet
        && !index.windows(4).any(|w| w == [0, 0, 0xe0, 0])
        && ["config", "config.worktree"]
            .iter()
            .all(|n| match fs::read_to_string(link.join(n)) {
                Ok(t) => tame_settings(&t),
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            })
}

fn tame_settings(text: &str) -> bool {
    let mut section = String::new();
    text.lines().map(str::trim).all(|l| {
        if l.is_empty() || l.starts_with(['#', ';']) {
            return true;
        }
        // Lines that go on would take a parser of their own.
        if l.ends_with('\\') {
            return false;
        }
        if let Some(h) = l.strip_prefix('[') {
            // The first of them, since a comment behind it may hold another.
            let Some((name, after)) = h.split_once(']') else {
                return false;
            };
            section = name
                .split([' ', '\t', '.'])
                .next()
                .unwrap_or_default()
                .to_lowercase();
            // `[a] b = c` is a setting too.
            return after.trim().is_empty();
        }
        let key = l.split('=').next().unwrap_or(l).trim().to_lowercase();
        let whole = format!("{section}.{key}");
        TAME.iter()
            .any(|t| whole == *t || (t.ends_with('.') && whole.starts_with(t)))
            || matches!(
                whole.as_str(),
                "remote.url" | "remote.fetch" | "remote.pushurl" | "remote.tagopt" | "remote.prune"
            )
    })
}

#[cfg(test)]
mod attacks;
#[cfg(test)]
mod searches;
#[cfg(test)]
mod tests;
