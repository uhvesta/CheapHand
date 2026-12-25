//! Commands that only look.
//!
//! The lists here name what is known to only read, option by option. Whatever isn't on them is
//! asked about, so a program, an option or a way to write something that nobody thought of is a
//! question too many and never a change that nobody saw.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::edits::{resolve, sed_script};
use super::{Script, Simple, Word};
use crate::glob::fits;

/// Programs that can only read and print, whatever words they are given.
const ANYHOW: [&str; 34] = [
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
    "stat",
    "tac",
    "true",
    "wc",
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

/// Programs whose version is all that is asked of them.
const VERSIONED: [&str; 26] = [
    "bash", "bazel", "bun", "cargo", "clang", "cmake", "deno", "docker", "gcc", "gh", "git", "go",
    "java", "jj", "kubectl", "make", "node", "npm", "php", "pip", "pnpm", "python", "python3",
    "ruby", "rustc", "yarn",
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
const SHOWABLE: [&str; 13] = [
    "EDITOR", "HOME", "HOSTNAME", "LANG", "LC_ALL", "LOGNAME", "OLDPWD", "PATH", "PWD", "SHELL",
    "TERM", "TMPDIR", "USER",
];
/// Parts of names that keys, tokens and passwords are kept under.
const SECRETS: [&str; 23] = [
    ".aws",
    ".azure",
    ".cheaphand",
    ".config/gcloud",
    ".config/gh",
    ".copilot",
    ".docker/config",
    ".env",
    ".gnupg",
    ".kube",
    ".netrc",
    ".npmrc",
    ".password-store",
    ".pgpass",
    ".pypirc",
    ".ssh",
    "/etc/shadow",
    "/etc/sudoers",
    "Keychains",
    "credential",
    "id_ed25519",
    "id_rsa",
    "secret",
];

/// Whether `text` names a place where secrets are kept, so that reading there is asked about.
pub(crate) fn sensitive(text: &str) -> bool {
    let low = text.to_lowercase();
    SECRETS.iter().any(|s| {
        // Files are found by a name in other letters on a Mac.
        text.contains(s) || (s.starts_with(['.', '/', 'i', 'K']) && low.contains(&s.to_lowercase()))
    }) || (text.contains("/proc") && text.contains("environ"))
}

/// Whether a path holds a pattern that the name of such a place fits.
fn finds_secrets(path: &str) -> bool {
    path.split('/')
        .filter(|p| p.starts_with('.') && p.contains(['*', '?', '[']))
        .any(|p| {
            let loose = p.replace(['?', '[', ']'], "*");
            SECRETS
                .iter()
                .filter_map(|s| s.split('/').next())
                .any(|s| s.starts_with('.') && fits(&loose, s))
        })
}

fn secret(w: &Word) -> bool {
    let mut without = w.text.clone();
    for v in w.vars.iter().rev() {
        without.replace_range(v.at.clone(), "");
    }
    sensitive(&w.text) || sensitive(&without) || (w.glob && finds_secrets(&w.text))
}

/// Whether the script names such a place, also where quotes hide it from who only looks at its text.
pub(crate) fn names_secrets(s: &Script, text: &str) -> bool {
    sensitive(text)
        || s.commands.iter().any(|c| {
            c.words.iter().any(secret)
                || c.redirects.iter().any(|r| secret(&r.target))
                || c.assigns.iter().any(|(_, v)| secret(v))
        })
        || s.loops.iter().any(|(_, l)| l.iter().any(secret))
}

/// Where a script runs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Here<'a> {
    pub cwd: &'a Path,
    /// The user has said that what is in this folder may run.
    pub trusted: bool,
}

/// Whether everything in the script only reads.
pub(crate) fn only_reads(s: &Script, here: Here<'_>) -> bool {
    let r = Reader::of(s, here);
    r.settled() && !s.commands.is_empty() && s.commands.iter().all(|c| r.command(c))
}

/// The same, but wherever that is, places with secrets included.
pub(crate) fn only_looks(s: &Script, here: Here<'_>) -> bool {
    let r = Reader {
        anywhere: true,
        ..Reader::of(s, here)
    };
    r.settled() && !s.commands.is_empty() && s.commands.iter().all(|c| r.command(c))
}

/// A word of a command with its variables filled in.
#[derive(Debug, Clone)]
struct Arg {
    text: String,
    /// It could turn out as any text, or as several words.
    any: bool,
    /// It holds a pattern, so it may be several names.
    many: bool,
}

/// How often the words of one command may differ before nobody follows any more.
const MOST_WAYS: usize = 64;

/// Judges the commands of a script by what the rest of it does.
pub(crate) struct Reader<'a> {
    script: &'a Script,
    here: Here<'a>,
    /// What the script gives its variables; `None` where that is only known when it runs.
    values: BTreeMap<&'a str, Option<Vec<&'a Word>>>,
    /// Every variable it sets is one that nothing goes by.
    harmless: bool,
    /// Folders it goes to.
    folders: Vec<&'a Word>,
    /// Places with secrets are no matter here.
    anywhere: bool,
}

impl<'a> Reader<'a> {
    pub fn of(script: &'a Script, here: Here<'a>) -> Self {
        let mut r = Self {
            script,
            here,
            values: BTreeMap::new(),
            harmless: true,
            folders: Vec::new(),
            anywhere: false,
        };
        for (name, words) in &script.loops {
            r.harmless &= own_name(name);
            for w in words {
                r.bind(name, w, true);
            }
        }
        for c in &script.commands {
            for (name, value) in c.assigns.iter().filter(|(n, _)| own_name(n)) {
                r.bind(name, value, false);
            }
            if let [first, to, ..] = &c.words[..]
                && first.text == "cd"
            {
                r.folders.push(to);
            }
        }
        r
    }

    fn bind(&mut self, name: &'a str, w: &'a Word, patterns: bool) {
        let clear = !w.dynamic
            && (patterns || !w.glob)
            && w.text
                .chars()
                .all(|c| c.is_alphanumeric() || "_./,:=@%+-*?[]!^".contains(c));
        let values = self.values.entry(name).or_insert_with(|| Some(Vec::new()));
        match values {
            Some(v) if clear => v.push(w),
            _ => *values = None,
        }
    }

    /// Nothing in the script stays open, and nothing it sets says what runs.
    pub fn settled(&self) -> bool {
        self.understood() && !self.script.loose
    }

    /// The same, but it may take its time.
    pub fn understood(&self) -> bool {
        !self.script.opaque && self.harmless
    }

    /// Whether `c`, a command of the script, only reads.
    pub fn command(&self, c: &Simple) -> bool {
        self.quiet(c) && self.variables(c) && self.words(&c.words)
    }

    /// It writes no file by way of the shell, and reads none that isn't one.
    fn quiet(&self, c: &Simple) -> bool {
        c.redirects.iter().all(|r| {
            if r.writes {
                r.target.plain() && r.target.text == "/dev/null"
            } else {
                self.ways(std::slice::from_ref(&r.target))
                    .is_some_and(|w| w.iter().flatten().all(|a| !a.any && a.reads_file()))
            }
        })
    }

    /// The variables it sets change nothing for what runs then.
    pub fn variables(&self, c: &Simple) -> bool {
        c.assigns.iter().all(|(name, v)| {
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
                n => own_name(n) && c.words.is_empty(),
            }
        })
    }

    /// Whether the command that these words are only reads, whatever its variables hold.
    pub fn words(&self, words: &[Word]) -> bool {
        let Some(first) = words.first() else {
            return true;
        };
        if !first.plain() {
            return false;
        }
        self.ways(words)
            .is_some_and(|ways| ways.iter().all(|args| self.reads(args)))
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
        let mut any = w.runs;
        let mut many = w.glob || w.braces;
        for v in w.vars.iter().rev() {
            match way.get(v.name.as_str()) {
                // What the user's own environment says.
                None => many |= !v.quoted,
                Some(None) => any = true,
                Some(Some(value)) => {
                    text.replace_range(v.at.clone(), &value.text);
                    // Names that a pattern finds may hold blanks.
                    any |= value.glob && !v.quoted;
                    many |= value.glob;
                }
            }
        }
        // Names that begin as somebody else likes may look like options.
        let bare = text.strip_prefix('-').unwrap_or(&text);
        any |= (many && bare.starts_with(['*', '?', '['])) || w.braces;
        // Braces could spell a name that would be asked about.
        let hidden = w.braces
            && (text.starts_with(['~', '/', '$', '.', '{'])
                || ["/.", "{.", ",.", ".."].iter().any(|s| text.contains(s)));
        let secret = sensitive(&text)
            || (many && finds_secrets(&text))
            || self
                .folders
                .iter()
                .any(|f| sensitive(&format!("{}/{text}", f.text)));
        (!hidden && (!secret || self.anywhere)).then_some(Arg { text, any, many })
    }

    fn reads(&self, args: &[Arg]) -> bool {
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
        if !args.iter().all(Arg::reads_file) {
            return false;
        }
        if ANYHOW.contains(&name) {
            return true;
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
            && VERSIONED.contains(&name)
            && (only.text == "--version"
                || (matches!(name, "go" | "docker" | "kubectl") && only.text == "version")
                || (matches!(name, "node" | "npm") && only.text == "-v"))
        {
            return true;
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
            "xargs" => xargs_reads(args),
            "git" => self.may_ask_git() && git_reads(args),
            "gh" => gh_reads(&texts),
            _ => false,
        }
    }

    /// Git runs programs that a repository's settings name, so it has to be the one that the
    /// session is about, and that one trusted or without such settings.
    fn may_ask_git(&self) -> bool {
        let own = repository(self.here.cwd);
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
        let mut parts: Vec<&str> = Vec::new();
        for p in self.text.split('/').filter(|p| !p.is_empty() && *p != ".") {
            // What a way up leads to counts as if it stood at the top.
            if p == ".." {
                parts.clear();
            } else {
                parts.push(p);
            }
        }
        let top = self.text.starts_with('/') || self.text.contains("..");
        if !top || self.text.starts_with("//") {
            return !self.text.starts_with("//");
        }
        match parts.first() {
            Some(&"dev") => parts == ["dev", "null"],
            Some(&"proc") => {
                matches!(
                    parts[1..],
                    ["cpuinfo"
                        | "filesystems"
                        | "loadavg"
                        | "meminfo"
                        | "stat"
                        | "uptime"
                        | "version"]
                )
            }
            Some(&"sys") => parts.get(1..3) == Some(&["fs", "cgroup"]),
            // `/*/x` could be any of these.
            Some(p) => !(self.many && p.contains(['*', '?', '[', '{'])),
            None => true,
        }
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

/// `jq` that looks at its input and not at the environment, where keys are.
fn jq_reads(args: &[&str]) -> bool {
    let words = |t: &str| {
        t.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|w| matches!(w, "env" | "ENV" | "import" | "include"))
    };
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
            a if words(a) => return false,
            _ => {}
        }
    }
    true
}

/// `xargs` with a command that only reads, whatever names it gets.
fn xargs_reads(args: &[Arg]) -> bool {
    let mark = |t: &str| !t.is_empty() && t.chars().all(|c| "{}%@_".contains(c));
    let mut rest = args;
    while let Some(o) = rest.first().filter(|o| o.text.starts_with('-')) {
        rest = match o.text.as_str() {
            "-0" | "-r" | "--null" | "--no-run-if-empty" => &rest[1..],
            "-n" | "-P" | "-L" | "-d" => match rest.get(1) {
                Some(v) if !v.text.starts_with('-') && !v.many => &rest[2..],
                _ => return false,
            },
            // What is filled in must not be the command itself.
            "-I" => match rest.get(1) {
                Some(v) if mark(&v.text) => &rest[2..],
                _ => return false,
            },
            o if o.strip_prefix("-I").is_some_and(mark) => &rest[1..],
            o if ["-n", "-P", "-L"]
                .iter()
                .any(|n| o.strip_prefix(n).is_some_and(number)) =>
            {
                &rest[1..]
            }
            _ => return false,
        };
    }
    rest.first()
        .is_some_and(|f| !f.many && ANYHOW.contains(&f.text.as_str()))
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
            let names = rest.iter().any(|w| about.contains(&w.text.as_str()));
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
    known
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
fn repository(at: &Path) -> Option<PathBuf> {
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
    let quiet = !link.join("modules").exists()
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
            let Some((name, after)) = h.rsplit_once(']') else {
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
mod tests;
