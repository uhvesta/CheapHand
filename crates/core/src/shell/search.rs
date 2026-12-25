//! What the words of a search say about the files it opens: where it looks, and what it leaves out.
//!
//! In doubt a file is looked at. So an option that nobody here knows leaves out nothing, a pattern
//! lets in whatever it may fit, and it leaves out only what it fits for sure.

use super::ignored::Ignored;
use super::places::{patterned, tidy};
use crate::glob::fits;

/// A word as a program gets it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Given<'a> {
    pub text: &'a str,
    /// It may turn out as any text, as none or as several words.
    pub open: bool,
    /// The shell looks for names that fit it.
    pub many: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Grep,
    Rg,
    Fd,
    Diff,
    Ls,
}

/// The options of a program that take a value.
struct Valued {
    short: &'static str,
    long: &'static [&'static str],
    /// The first letters of a long option will do.
    cut: bool,
}

const GREP: Valued = Valued {
    short: "ABCDXdefm",
    long: &[
        "--after-context",
        "--before-context",
        "--binary-files",
        "--context",
        "--devices",
        "--directories",
        "--exclude",
        "--exclude-dir",
        "--exclude-from",
        "--file",
        "--group-separator",
        "--include",
        "--label",
        "--max-count",
        "--regexp",
    ],
    cut: true,
};
const RG: Valued = Valued {
    short: "ABCEMTdefgjmrt",
    long: &[
        "--after-context",
        "--before-context",
        "--color",
        "--colors",
        "--context",
        "--context-separator",
        "--dfa-size-limit",
        "--encoding",
        "--engine",
        "--field-context-separator",
        "--field-match-separator",
        "--file",
        "--glob",
        "--hostname-bin",
        "--hyperlink-format",
        "--iglob",
        "--ignore-file",
        "--max-columns",
        "--max-count",
        "--max-depth",
        "--max-filesize",
        "--path-separator",
        "--pre",
        "--pre-glob",
        "--regex-size-limit",
        "--regexp",
        "--replace",
        "--sort",
        "--sortr",
        "--threads",
        "--type",
        "--type-add",
        "--type-clear",
        "--type-not",
    ],
    cut: false,
};
const FD: Valued = Valued {
    short: "EScdejot",
    long: &["--exclude", "--extension", "--max-depth", "--type"],
    cut: false,
};
const DIFF: Valued = Valued {
    short: "CDFILSUWXx",
    long: &[
        "--changed-group-format",
        "--exclude",
        "--exclude-from",
        "--from-file",
        "--horizon-lines",
        "--ifdef",
        "--ignore-matching-lines",
        "--label",
        "--line-format",
        "--new-group-format",
        "--new-line-format",
        "--old-group-format",
        "--old-line-format",
        "--palette",
        "--show-function-line",
        "--starting-file",
        "--tabsize",
        "--to-file",
        "--unchanged-group-format",
        "--unchanged-line-format",
        "--width",
    ],
    cut: true,
};
const LS: Valued = Valued {
    short: "ITw",
    long: &[
        "--block-size",
        "--format",
        "--hide",
        "--ignore",
        "--indicator-style",
        "--quoting-style",
        "--sort",
        "--tabsize",
        "--time",
        "--time-style",
        "--width",
    ],
    cut: true,
};
pub(super) const GIT_VALUED: (&str, &[&str]) = ("ABCefmx", &["--max-count", "--max-depth"]);

/// What the types of `rg` fit, for those where the end of a name says it all.
const TYPES: [(&str, &[&str]); 25] = [
    ("c", &["c", "h", "cats", "in"]),
    (
        "cpp",
        &[
            "c", "h", "cc", "cpp", "cxx", "hh", "hpp", "hxx", "in", "inl",
        ],
    ),
    ("cs", &["cs"]),
    ("csharp", &["cs"]),
    ("css", &["css", "scss"]),
    ("go", &["go"]),
    ("h", &["h", "hh", "hpp"]),
    ("html", &["ejs", "htm", "html"]),
    ("js", &["cjs", "js", "jsx", "mjs", "vue"]),
    ("json", &["json", "lock", "sarif"]),
    ("kotlin", &["kt", "kts"]),
    ("lua", &["lua"]),
    (
        "markdown",
        &["markdown", "md", "mdown", "mdwn", "mdx", "mkd", "mkdn"],
    ),
    (
        "md",
        &["markdown", "md", "mdown", "mdwn", "mdx", "mkd", "mkdn"],
    ),
    (
        "php",
        &[
            "php", "php3", "php4", "php5", "php7", "php8", "pht", "phtml",
        ],
    ),
    ("py", &["py", "pyi"]),
    ("python", &["py", "pyi"]),
    ("rust", &["rs"]),
    ("scala", &["sbt", "scala"]),
    ("sql", &["psql", "sql"]),
    ("swift", &["swift"]),
    ("toml", &["lock", "toml"]),
    ("ts", &["cts", "mts", "ts", "tsx"]),
    ("typescript", &["cts", "mts", "ts", "tsx"]),
    ("yaml", &["yaml", "yml"]),
];

/// A pattern as one with only `*` in it, which fits all that the other does.
fn loosen(p: &str) -> String {
    let (mut out, mut c) = (String::new(), p.chars());
    while let Some(x) = c.next() {
        match x {
            '\\' => out.extend(c.next()),
            '?' => out.push('*'),
            // Up to the last one that may close it.
            '[' | '{' => {
                let rest = c.as_str();
                let end = rest.rfind(if x == '[' { ']' } else { '}' });
                out.push('*');
                c = rest[end.map_or(0, |e| e + 1)..].chars();
            }
            _ => out.push(x),
        }
    }
    out
}

/// Whether the pattern `p` may fit `text`, with small letters for large ones, and `*` also for `/`.
/// A `text` with a `*` in it stands for many.
pub(super) fn may(p: &str, text: &str) -> bool {
    let (p, text) = (loosen(&p.to_lowercase()), text.to_lowercase());
    fits(&p, &text) || (text.contains('*') && fits(&p, &text.replace('*', "")))
}

/// Whether it fits for sure.
pub(super) fn surely(p: &str, text: &str) -> bool {
    !p.contains(['?', '[', '{', '\\']) && fits(p, text)
}

/// The same for a path, where `*` stops at a `/` and `**` doesn't.
pub(super) fn surely_path(p: &str, path: &str) -> bool {
    fn all(p: &[&str], s: &[&str]) -> bool {
        match (p, s) {
            ([], _) => s.is_empty(),
            (["**"], _) => !s.is_empty(),
            (["**", p @ ..], _) => (0..=s.len()).any(|i| all(p, &s[i..])),
            ([a, p @ ..], [b, s @ ..]) => !a.contains("**") && surely(a, b) && all(p, s),
            _ => false,
        }
    }
    let of = |t: &str| t.split('/').map(str::to_owned).collect::<Vec<_>>();
    let (p, s) = (of(p), of(path));
    let p: Vec<_> = p.iter().map(String::as_str).collect();
    let s: Vec<_> = s.iter().map(String::as_str).collect();
    // Each `**` tries every place.
    p.iter().filter(|p| **p == "**").count() <= 2 && all(&p, &s)
}

/// A pattern as `.gitignore` has them, and `rg -g` too.
#[derive(Debug, Clone)]
pub(super) struct Glob {
    text: String,
    /// It counts from the folder where it stands and not for a name anywhere.
    whole: bool,
    /// It is about folders alone.
    folders: bool,
    fold: bool,
}

impl Glob {
    /// One that is just what it says, as for `grep` and `diff`, which hold it against names.
    fn plain(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            whole: text.contains('/'),
            folders: false,
            fold: false,
        }
    }

    /// `None` where it is empty or a comment.
    pub fn read(text: &str, fold: bool) -> Option<Self> {
        let t = text.trim_end();
        if t.is_empty() || t.starts_with('#') {
            return None;
        }
        let bare = t.trim_end_matches('/');
        let whole = bare.contains('/');
        let bare = bare.strip_prefix('/').unwrap_or(bare);
        Some(Self {
            text: if fold {
                bare.to_lowercase()
            } else {
                bare.to_owned()
            },
            whole,
            folders: t.ends_with('/'),
            fold,
        })
    }

    /// Whether it may fit the path `at`, which ends in `name`. `None` is one that nobody can tell.
    pub fn may(&self, at: Option<&str>, name: &str) -> bool {
        if !self.whole {
            return may(&self.text, name);
        }
        let p = self.text.replace("/**/", "*");
        let p = p.strip_prefix("**/").map_or(p.clone(), |p| format!("*{p}"));
        at.is_none_or(|at| may(&p, at))
    }

    /// Whether it fits for sure what is at `at`, a `folder` or a file.
    pub fn surely(&self, at: Option<&str>, name: &str, folder: bool) -> bool {
        if self.folders && !folder {
            return false;
        }
        let low = |t: &str| {
            if self.fold {
                t.to_lowercase()
            } else {
                t.to_owned()
            }
        };
        if self.whole {
            at.is_some_and(|at| surely_path(&self.text, &low(at)))
        } else {
            surely(&self.text, &low(name))
        }
    }
}

#[derive(Debug, Clone)]
enum Rule {
    Lets(Glob),
    Bars(Glob),
}

/// What a search is told.
#[derive(Debug)]
pub(super) struct Search {
    tool: Tool,
    /// Where it looks. Nowhere named is where it is.
    pub places: Vec<String>,
    rules: Vec<Rule>,
    /// Folders alone are left out by these.
    folders: Vec<String>,
    /// It takes names with a dot in front too.
    hidden: bool,
    /// It goes into folders.
    deep: bool,
    /// It goes after links.
    pub follow: bool,
    /// It keeps to what `.gitignore` and its kind say.
    heeds: bool,
    /// Ends of the names it takes, if it says so, and whether it names a kind that isn't known.
    ends: Vec<String>,
    kinds: bool,
}

/// Where a search begins, from where it is. `None` is a place that nobody can tell.
pub(super) struct Start {
    from: Option<String>,
}

impl Start {
    pub fn of(named: &str) -> Self {
        let plain = !named.starts_with(['/', '~']) && !named.contains("..");
        let plain = plain && !named.contains('$') && !patterned(named);
        let from = plain.then(|| tidy(named));
        Self { from }
    }

    /// The path of `rest` in it from where the search is.
    fn join(&self, rest: &str) -> Option<String> {
        self.from.as_deref().map(|f| match f {
            "" => rest.to_owned(),
            f => format!("{f}/{rest}"),
        })
    }
}

/// An option with its value, or another word.
pub(super) enum Part<'a> {
    Option(String, Option<&'a str>),
    /// Whether it came after `--`.
    Plain(Given<'a>, bool),
    /// The value of an option, or another word, or one more option.
    Either(Given<'a>),
    /// The value of an option, of which the shell may make several words.
    More(Given<'a>),
}

/// Tells options and their values from other words, for a program whose options with values are
/// these.
pub(super) fn parts<'a>(
    (short, long): (&str, &[&str]),
    cut: bool,
    words: &[Given<'a>],
) -> Vec<Part<'a>> {
    let (mut out, mut end) = (Vec::new(), false);
    let mut rest = words.iter();
    while let Some(g) = rest.next() {
        let w = g.text;
        if end || !w.starts_with('-') || w == "-" {
            out.push(Part::Plain(*g, end));
        } else if w == "--" {
            end = true;
        } else if w.starts_with("--") {
            let (name, value) = w.split_once('=').map_or((w, None), |(n, v)| (n, Some(v)));
            let known = long.contains(&name);
            if value.is_none() && known {
                let v = rest.next();
                out.push(Part::Option(name.to_owned(), v.map(|v| v.text)));
                // The shell may make several of it, and the option takes only the first.
                out.extend(v.filter(|v| v.many).map(|v| Part::More(*v)));
                continue;
            }
            out.push(Part::Option(name.to_owned(), value));
            // A cut name may be that of an option with a value, or of another. So the next word
            // is no option, and what it is is left open.
            if value.is_none()
                && cut
                && long.iter().any(|l| l.starts_with(name))
                && let Some(v) = rest.next()
            {
                out.push(Part::Either(*v));
            }
        } else {
            // `-nVALUE`, `-n VALUE`, and letters in a row.
            for (i, c) in w.char_indices().skip(1) {
                let name = format!("-{c}");
                if !short.contains(c) {
                    out.push(Part::Option(name, None));
                    continue;
                }
                let v = &w[i + c.len_utf8()..];
                let mut more = None;
                let v = if v.is_empty() {
                    let v = rest.next();
                    more = v.filter(|v| v.many);
                    v.map(|v| v.text)
                } else {
                    Some(v)
                };
                out.push(Part::Option(name, v));
                out.extend(more.map(|v| Part::More(*v)));
                break;
            }
        }
    }
    out
}

impl Search {
    pub fn read(tool: Tool, words: &[Given<'_>]) -> Self {
        let mut s = Self {
            tool,
            places: Vec::new(),
            rules: Vec::new(),
            folders: Vec::new(),
            hidden: matches!(tool, Tool::Grep | Tool::Diff),
            deep: tool != Tool::Ls && tool != Tool::Diff,
            follow: tool == Tool::Diff,
            heeds: matches!(tool, Tool::Rg | Tool::Fd),
            ends: Vec::new(),
            kinds: false,
        };
        let v = match tool {
            Tool::Grep => GREP,
            Tool::Rg => RG,
            Tool::Fd => FD,
            Tool::Diff => DIFF,
            Tool::Ls => LS,
        };
        // The first word is what it looks for, unless an option brings that.
        let mut brought = matches!(tool, Tool::Diff | Tool::Ls);
        let (mut plain, mut glob) = (Vec::new(), false);
        for p in parts((v.short, v.long), v.cut, words) {
            match p {
                Part::Plain(g, _) => plain.push(g),
                // It may be what is looked for, too, and then the next is a place, or there is none.
                Part::More(g) => s.places.extend([g.text.to_owned(), ".".to_owned()]),
                Part::Either(g) => {
                    s.places.extend([g.text.to_owned(), ".".to_owned()]);
                    (s.hidden, s.deep, s.follow) = (true, true, true);
                }
                Part::Option(name, value) => {
                    let n = name.as_str();
                    glob |= matches!(n, "-g" | "--glob");
                    brought |= match tool {
                        Tool::Grep => {
                            matches!(n, "-e" | "-f")
                                || (n.len() > 4 && "--regexp".starts_with(n))
                                || (n.len() > 3 && "--file".starts_with(n))
                        }
                        Tool::Rg => {
                            matches!(n, "-e" | "-f" | "--regexp" | "--file" | "--files")
                        }
                        _ => false,
                    };
                    s.option(n, value);
                }
            }
        }
        if !brought && !plain.is_empty() {
            let first = plain.remove(0);
            // The shell makes several of it, and the others are places.
            if first.many {
                plain.push(first);
            } else if tool == Tool::Fd && glob {
                let only = Glob::read(first.text, false).map(Rule::Lets);
                s.rules.splice(..0, only);
            }
        }
        // `rg` puts every `--iglob` behind every `-g`, in whatever order they were given.
        s.rules.sort_by_key(|r| match r {
            Rule::Lets(g) | Rule::Bars(g) => g.fold,
        });
        s.places.extend(plain.iter().map(|g| g.text.to_owned()));
        // From more than one place, `rg` forgets which folder a pattern of `.gitignore` counts from.
        s.heeds &= s.places.len() < 2;
        if words.iter().any(|w| w.open) {
            s.doubt();
        }
        s
    }

    /// Nobody can tell what it is told, so it looks everywhere it may.
    fn doubt(&mut self) {
        self.rules.clear();
        self.folders.clear();
        self.ends.clear();
        (self.hidden, self.deep, self.heeds) = (true, true, false);
        self.places.push(".".to_owned());
    }

    fn option(&mut self, name: &str, value: Option<&str>) {
        let text = value.unwrap_or_default();
        // The start of a long name is enough for some.
        let is = |long: &str, least: usize| name.len() >= least && long.starts_with(name);
        match self.tool {
            Tool::Grep => {
                self.follow |= name == "-R" || is("--dereference-recursive", 4);
                match name {
                    "--include" => self.rules.push(Rule::Lets(Glob::plain(text))),
                    "--exclude" => self.rules.push(Rule::Bars(Glob::plain(text))),
                    "--exclude-dir" => self.folders.push(text.trim_end_matches('/').to_owned()),
                    _ => {}
                }
            }
            Tool::Diff => {
                self.deep |= name == "-r" || is("--recursive", 4);
                match name {
                    "-x" | "--exclude" => self.rules.push(Rule::Bars(Glob::plain(text))),
                    _ if is("--from-file", 4) || is("--to-file", 4) => {
                        self.places.push(text.to_owned());
                    }
                    _ => {}
                }
            }
            Tool::Ls => {
                self.deep |= name == "-R" || is("--recursive", 3);
                self.follow |= name == "-L";
                self.hidden |= matches!(name, "-a" | "-A" | "-f") || is("--all", 3);
                self.hidden |= is("--almost-all", 3);
                if matches!(name, "-I" | "--ignore") {
                    self.rules.push(Rule::Bars(Glob::plain(text)));
                }
            }
            Tool::Rg | Tool::Fd => {
                let rg = self.tool == Tool::Rg;
                self.follow |= matches!(name, "-L" | "--follow");
                self.hidden |= matches!(name, "-H" | "--hidden") && !rg;
                self.hidden |= matches!(name, "-." | "--hidden") && rg;
                let bare = matches!(name, "-u" | "--unrestricted");
                self.hidden |= bare;
                self.heeds &= !(bare || name.starts_with("--no-") || (name == "-I" && !rg));
                // `-g=x` is `-g x`.
                let text = match name.len() {
                    2 => text.strip_prefix('=').unwrap_or(text),
                    _ => text,
                };
                match name {
                    "-g" | "--glob" | "--iglob" if rg => {
                        let fold = name == "--iglob";
                        let (bar, t) = text.strip_prefix('!').map_or((false, text), |t| (true, t));
                        let kind = if bar { Rule::Bars } else { Rule::Lets };
                        self.rules.extend(Glob::read(t, fold).map(kind));
                    }
                    "-E" | "--exclude" if !rg => {
                        self.rules.extend(Glob::read(text, false).map(Rule::Bars));
                    }
                    "-e" | "--extension" if !rg => {
                        self.ends.push(text.trim_start_matches('.').to_lowercase());
                    }
                    "-t" | "--type" if rg => {
                        let known = TYPES.iter().find(|(n, _)| *n == text);
                        self.kinds |= known.is_none();
                        let ends = known.map_or(&[][..], |(_, e)| *e);
                        self.ends.extend(ends.iter().map(|e| (*e).to_owned()));
                    }
                    "--type-add" => self.kinds = true,
                    _ => {}
                }
            }
        }
    }

    /// Whether it looks at the file `rest`, a path from where it starts.
    pub fn takes(&self, start: &Start, rest: &str, ignored: &Ignored<'_>) -> bool {
        (self.deep || !rest.contains('/')) && self.reaches(start, rest, ignored, false)
    }

    /// Whether it may go into the folder `rest`.
    pub fn enters(&self, start: &Start, rest: &str, ignored: &Ignored<'_>) -> bool {
        self.deep && self.reaches(start, rest, ignored, true)
    }

    fn reaches(&self, start: &Start, rest: &str, ignored: &Ignored<'_>, dir: bool) -> bool {
        let ends = rest.match_indices('/').map(|(i, _)| i).chain([rest.len()]);
        ends.into_iter().all(|end| {
            let at = &rest[..end];
            let folder = dir || end < rest.len();
            let name = at.rsplit('/').next().unwrap_or(at);
            match self.tool {
                Tool::Grep if folder => !self.folders.iter().any(|f| surely(f, name)),
                Tool::Grep => self.greps(name),
                Tool::Diff | Tool::Ls => {
                    let dot = name.starts_with('.') && !self.hidden;
                    // The `*` of `ls` doesn't stand for a dot in front.
                    let open = |g: &Glob| {
                        let hides = name.starts_with('.') && !g.text.starts_with('.');
                        self.tool == Tool::Ls && hides
                    };
                    let barred = |r: &Rule| matches!(r, Rule::Bars(g) if !open(g) && g.surely(None, name, folder));
                    !dot && !self.rules.iter().any(barred)
                }
                Tool::Rg | Tool::Fd => self.lets(start, at, name, folder, ignored),
            }
        })
    }

    /// The last that fits decides, and where none does, whether the first lets something in.
    fn greps(&self, name: &str) -> bool {
        let fit = self.rules.iter().rev().find_map(|r| match r {
            Rule::Lets(g) => g.may(None, name).then_some(true),
            Rule::Bars(g) => g.surely(None, name, false).then_some(false),
        });
        fit.unwrap_or(!matches!(self.rules.first(), Some(Rule::Lets(_))))
    }

    fn lets(
        &self,
        start: &Start,
        at: &str,
        name: &str,
        folder: bool,
        ignored: &Ignored<'_>,
    ) -> bool {
        let from = start.join(at);
        let from = from.as_deref();
        let fit = self.rules.iter().rev().find_map(|r| match r {
            Rule::Lets(g) => g.may(from, name).then_some(true),
            Rule::Bars(g) => g.surely(from, name, folder).then_some(false),
        });
        if let Some(fit) = fit {
            return fit;
        }
        let mut shown = self.hidden || !name.starts_with('.');
        if !folder {
            if self.rules.iter().any(|r| matches!(r, Rule::Lets(_))) {
                return false;
            }
            if self.kinds || !self.ends.is_empty() {
                let low = name.to_lowercase();
                let of = |e: &String| {
                    low.strip_suffix(e.as_str())
                        .is_some_and(|n| n.ends_with('.'))
                };
                if !self.kinds && !self.ends.iter().any(of) {
                    return false;
                }
                // What is of a kind it names is shown though it is hidden.
                shown |= self.tool == Tool::Rg;
            }
        }
        if self.heeds && from.is_some() && ignored.leaves_out(at, name, folder) {
            return false;
        }
        shown || ignored.may_bring_back(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_let_in_in_doubt_and_leave_out_for_sure() {
        for (p, at) in [
            ("conf", "a/conf"),
            ("conf/", "conf"),
            ("/conf", "conf"),
            ("/conf/id_rsa", "conf/id_rsa"),
            ("conf/*", "conf/id_rsa"),
            ("conf/**", "conf/a/b"),
            ("**/b", "a/b"),
            ("**/b", "b"),
            ("a/**/b", "a/b"),
            ("a/**/b", "a/x/y/b"),
            ("*.pem", "a/b.pem"),
        ] {
            let g = Glob::read(p, false).unwrap();
            let name = at.rsplit('/').next().unwrap();
            assert!(g.surely(Some(at), name, true), "{p} {at}");
            assert!(g.may(Some(at), name), "{p} {at}");
            assert_eq!(g.surely(Some(at), name, false), p != "conf/", "{p} {at}");
        }
        for (p, at) in [
            ("*/b", "x/a/b"),
            ("/b", "a/b"),
            ("b/", "b"),
            ("a/b", "x/a/b"),
            ("a\\*", "a\\b"),
            ("[ab]", "a"),
            ("a/**", "a"),
        ] {
            let g = Glob::read(p, false).unwrap();
            let name = at.rsplit('/').next().unwrap();
            assert!(!g.surely(Some(at), name, false), "{p} {at}");
        }
        for (p, name) in [
            ("i\\d_r*", "id_rsa"),
            (".e[a-n]v", ".env"),
            (".{env,x}", ".env"),
            ("ID_*", "id_rsa"),
            ("*.p[]e]m", "a.pem"),
            ("cred*", "*credentials*"),
        ] {
            assert!(may(p, name), "{p}");
        }
        assert!(Glob::read("# x", false).is_none() && Glob::read(" ", false).is_none());
    }
}
