//! Places where keys, tokens and passwords are kept, and what leads to them: links, patterns, ways
//! around and whole folders.

use std::fs;
use std::path::{Component, Path, PathBuf};

use super::Here;
use super::reads::repository;
use crate::glob::fits;

/// Parts of paths that keys, tokens and passwords are kept under.
const SECRETS: [&str; 34] = [
    ".aws",
    ".azure",
    ".bash_history",
    ".boto",
    ".cheaphand",
    ".claude.json",
    ".codex/auth",
    ".config/gcloud",
    ".config/gh",
    ".config/hub",
    ".config/op",
    ".copilot",
    ".docker/config",
    ".env",
    ".gnupg",
    ".kube",
    ".m2/settings",
    ".my.cnf",
    ".netrc",
    ".npmrc",
    ".password-store",
    ".pgpass",
    ".pypirc",
    ".s3cfg",
    ".ssh",
    ".vault-token",
    ".zsh_history",
    "/etc/gshadow",
    "/etc/shadow",
    "/etc/sudoers",
    "Keychains",
    "id_ecdsa",
    "id_ed25519",
    "id_rsa",
];
/// The same, but code goes by such names too.
const WORDS: [&str; 3] = [".pem", "credential", "secret"];
/// Files that code isn't in. No ending is one of them.
const PLAIN: [&str; 15] = [
    "",
    "cfg",
    "conf",
    "enc",
    "env",
    "ini",
    "json",
    "key",
    "pem",
    "properties",
    "toml",
    "txt",
    "xml",
    "yaml",
    "yml",
];
/// Names that begin like that of a place with keys and are there to be copied.
const EXAMPLES: [&str; 3] = [".env.example", ".env.sample", ".env.template"];
/// Where others' code is kept as it was fetched. Nobody has a key there, though tests may.
const FETCHED: [&str; 7] = [
    "~/.cargo/git/checkouts",
    "~/.cargo/registry/src",
    "~/.rustup/toolchains",
    "~/go/pkg/mod",
    "/usr/include",
    "/usr/lib",
    "/usr/share",
];

/// Most entries of a folder that are looked at, and most names that a pattern may find. With more,
/// a person is asked.
const MOST_SEEN: usize = 20_000;
/// Most ways to write out a word with braces.
const MOST_SPELLED: usize = 256;

fn keeps(text: &str) -> bool {
    let low = text.to_lowercase();
    SECRETS.iter().any(|s| {
        // Files are found by a name in other letters on a Mac.
        text.contains(s) || (s.starts_with(['.', '/', 'i', 'K']) && low.contains(&s.to_lowercase()))
    }) || (text.contains("/proc") && text.contains("environ"))
}

/// Whether `text` names a place where secrets are kept, so that reading there is asked about,
/// however it goes about it: `a/./b`, `a//b` and `a/x/../b` are the same.
pub(crate) fn sensitive(text: &str) -> bool {
    let any = |t: &str| keeps(t) || WORDS.iter().any(|w| t.contains(w));
    any(text) || (["//", "/."].iter().any(|s| text.contains(s)) && any(&tidy(text)))
}

/// A path without what leads nowhere in it, as far as its text says.
fn tidy(text: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in text.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if p == ".." && parts.last().is_some_and(|l| *l != "..") {
            parts.pop();
        } else {
            parts.push(p);
        }
    }
    let top = if text.starts_with('/') { "/" } else { "" };
    format!("{top}{}", parts.join("/"))
}

/// A pattern of the shell as one with only `*` in it, which fits all that the other does.
pub(super) fn loosen(pattern: &str) -> String {
    let p = pattern.replace('?', "*");
    match (p.find('['), p.rfind(']')) {
        (Some(a), Some(b)) if a < b => format!("{}*{}", &p[..a], &p[b + 1..]),
        _ => p.replace('[', "*"),
    }
}

/// Whether a path holds a pattern that the name of such a place fits, there or not.
pub(super) fn finds_secrets(path: &str) -> bool {
    path.split('/')
        .filter(|p| p.starts_with('.') && patterned(p))
        .any(|p| {
            let loose = loosen(p);
            SECRETS
                .iter()
                .filter_map(|s| s.split('/').next())
                .any(|s| s.starts_with('.') && fits(&loose, s))
        })
}

pub(super) fn patterned(text: &str) -> bool {
    text.contains(['*', '?', '['])
}

/// A word with braces as the words that the shell makes of it, or `None` for too many. A row such
/// as `{a..z}` becomes a `*`.
pub(super) fn spelled(text: &str) -> Option<Vec<String>> {
    let Some(open) = text.find('{') else {
        return Some(vec![text.to_owned()]);
    };
    let (mut depth, mut from, mut parts, mut end) = (0, open + 1, Vec::new(), None);
    for (i, c) in text[open..].char_indices().map(|(i, c)| (open + i, c)) {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 1 => {
                parts.push(&text[from..i]);
                from = i + 1;
            }
            _ => {}
        }
        if depth == 0 {
            parts.push(&text[from..i]);
            end = Some(i + 1);
            break;
        }
    }
    let (head, one) = (&text[..open], &text[open..=open]);
    // `{` alone, or `{x}`, stands for itself.
    let (parts, rest) = match end {
        None => (vec![one], open + 1),
        Some(e) if parts.len() == 1 && parts[0].contains("..") => (vec!["*"], e),
        Some(_) if parts.len() == 1 => (vec![one], open + 1),
        Some(e) => (parts, e),
    };
    let after = spelled(&text[rest..])?;
    let mut out = Vec::new();
    for p in parts {
        // What is within may hold more of them.
        let own = if p == one {
            vec![p.to_owned()]
        } else {
            spelled(p)?
        };
        for o in own {
            out.extend(after.iter().map(|a| format!("{head}{o}{a}")));
        }
        if out.len() > MOST_SPELLED {
            return None;
        }
    }
    Some(out)
}

/// Whether the shell would find a device there, which may wait for ever, or what a process keeps
/// to itself.
pub(super) fn is_file(text: &str, many: bool) -> bool {
    let mut parts: Vec<&str> = Vec::new();
    for p in text.split('/').filter(|p| !p.is_empty() && *p != ".") {
        // What a way up leads to counts as if it stood at the top.
        if p == ".." {
            parts.clear();
        } else {
            parts.push(p);
        }
    }
    let top = text.starts_with('/') || text.contains("..");
    if !top || text.starts_with("//") {
        return !text.starts_with("//");
    }
    match parts.first() {
        Some(&"dev") => parts == ["dev", "null"],
        Some(&"proc") => {
            matches!(
                parts[1..],
                [
                    "cpuinfo"
                        | "filesystems"
                        | "loadavg"
                        | "meminfo"
                        | "stat"
                        | "uptime"
                        | "version"
                ]
            )
        }
        Some(&"sys") => parts.get(1..3) == Some(&["fs", "cgroup"]),
        // `/*/x` could be any of these.
        Some(p) => !(many && p.contains(['*', '?', '[', '{'])),
        None => true,
    }
}

/// The folders a script works in, and what is around them.
pub(super) struct Places<'a> {
    here: Here<'a>,
    /// Where the script may be when it names a path: where it began, and wherever it goes from
    /// there.
    at: Vec<PathBuf>,
    /// The repository around the first of them, or that folder itself.
    project: PathBuf,
    /// The user's folder by its real name.
    home: PathBuf,
}

/// What the folder of a search is looked through for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum For {
    /// Files with keys, and links to them.
    Keys,
    /// Links to them alone, and names that would be read as two.
    Links,
}

impl<'a> Places<'a> {
    pub fn of(here: Here<'a>, folders: &[&str]) -> Self {
        let project = repository(here.cwd).unwrap_or_else(|| real(here.cwd));
        let mut p = Self {
            here,
            at: vec![here.cwd.to_owned()],
            project,
            home: real(here.home),
        };
        for f in folders {
            let next: Vec<PathBuf> =
                p.at.iter()
                    .filter_map(|at| {
                        let to = p.path(at, f)?;
                        // `cd` goes back the way it came, also out of a link.
                        let plain = PathBuf::from(tidy(&to.to_string_lossy()));
                        Some(if plain.is_dir() { plain } else { real(&to) })
                    })
                    .filter(|n| !p.at.contains(n))
                    .collect();
            p.at.extend(next);
        }
        p
    }

    /// The path that `text` names from `at`. `None` is one that nobody can tell.
    fn path(&self, at: &Path, text: &str) -> Option<PathBuf> {
        for (name, is) in [("HOME", self.here.home), ("PWD", at)] {
            for v in [format!("${{{name}}}"), format!("${name}")] {
                if let Some(rest) = text.strip_prefix(&v)
                    && (rest.is_empty() || rest.starts_with('/'))
                {
                    return Some(is.join(rest.trim_start_matches('/')));
                }
            }
        }
        match text.strip_prefix('~') {
            Some("") => Some(self.here.home.to_owned()),
            Some(rest) if rest.starts_with('/') => {
                Some(self.here.home.join(rest.trim_start_matches('/')))
            }
            // `~name`, `~+` and `~-`.
            Some(_) => None,
            None => Some(at.join(text)),
        }
    }

    /// The name of the user's folder, which is that of the user.
    pub fn user(&self) -> String {
        let name = self.here.home.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    /// Whether what is at `path`, links followed, is a place with keys or no file.
    pub fn closed(&self, path: &Path) -> bool {
        let to = real(path);
        if let Ok(own) = to.strip_prefix(&self.project) {
            let own = own.to_string_lossy();
            let name = own.rsplit('/').next().unwrap_or_default();
            let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
            return keeps(&own)
                || (PLAIN.contains(&ending) && WORDS.iter().any(|w| own.contains(w)));
        }
        let text = to.to_string_lossy();
        !is_file(&text, false) || sensitive(&text) || self.is_own(&to)
    }

    /// Whether a file of the project is one that keys are kept in.
    pub fn is_key(&self, path: &Path) -> bool {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        !EXAMPLES.contains(&&*name) && self.closed(path)
    }

    /// The folders of the project that a search through `named` goes into, each with how it was
    /// named. Without any it is where the script is.
    pub fn searched(&self, named: &[String]) -> Vec<(String, PathBuf)> {
        let here = [String::new()];
        let there: Vec<&String> = named.iter().filter(|n| self.is_there(n)).collect();
        let named = if there.is_empty() {
            here.iter().collect()
        } else {
            there
        };
        let mut out = Vec::new();
        for n in named {
            for p in self.all(n, patterned(n)).unwrap_or_default() {
                let p = real(&p);
                if p.is_dir() && p.starts_with(&self.project) {
                    out.push((n.clone(), p));
                }
            }
        }
        out
    }

    /// Whether there is anything where `text` leads to.
    pub fn is_there(&self, text: &str) -> bool {
        self.all(text, patterned(text))
            .is_none_or(|all| all.iter().any(|p| p.exists()))
    }

    /// Whether Git has the file `path` of the project, as far as that can be told.
    pub fn tracks(&self, path: &Path) -> bool {
        let Ok(index) = fs::read(self.project.join(".git/index")) else {
            // Without one there is nothing, and with a worktree it is somewhere else.
            return self.project.join(".git").is_file();
        };
        let Ok(at) = path.strip_prefix(&self.project) else {
            return true;
        };
        // From the fourth version on, names are only written out in part.
        let whole = index
            .get(4..8)
            .is_some_and(|v| matches!(v, [0, 0, 0, 2 | 3]));
        let mut name = at.to_string_lossy().into_owned().into_bytes();
        name.push(0);
        !whole || index.windows(name.len()).any(|w| w == name)
    }

    /// Whether it is in cheaphand's own folder, with the conversations and the server's token.
    fn is_own(&self, to: &Path) -> bool {
        let own = self.here.own;
        !own.as_os_str().is_empty() && to.starts_with(real(own))
    }

    /// Everything that `text` may name, wherever the script is. `None` is what nobody can tell.
    fn all(&self, text: &str, many: bool) -> Option<Vec<PathBuf>> {
        let mut out = Vec::new();
        for at in &self.at {
            let path = self.path(at, text)?;
            if !many {
                out.push(path);
                continue;
            }
            let mut found = vec![PathBuf::new()];
            for c in path.components() {
                let name = c.as_os_str().to_string_lossy();
                if !patterned(&name) || !matches!(c, Component::Normal(_)) {
                    found.iter_mut().for_each(|f| f.push(c));
                    continue;
                }
                let loose = loosen(&name);
                let fit = |f: &PathBuf| {
                    let names = fs::read_dir(f).into_iter().flatten().flatten();
                    let names = names.map(|e| e.file_name().to_string_lossy().into_owned());
                    let shown = |n: &String| name.starts_with('.') || !n.starts_with('.');
                    let good = names.filter(|n| fits(&loose, n) && shown(n));
                    good.map(|n| f.join(n)).collect::<Vec<_>>()
                };
                found = found.iter().flat_map(fit).collect();
                if found.len() > MOST_SEEN {
                    return None;
                }
            }
            out.extend(found);
        }
        Some(out)
    }

    /// Whether `text` leads to a place with keys, itself or by a pattern or a link.
    pub fn leads(&self, text: &str, many: bool) -> bool {
        self.all(text, many)
            .is_none_or(|all| all.iter().any(|p| self.closed(p)))
    }

    /// Whether a search through what `text` names would open a place with keys. `follow` says that
    /// it goes after links.
    ///
    /// In the project it is only links that count here: a search there is what everybody does, and
    /// its own `.env` is a matter for [`super::keys`].
    pub fn holds(&self, text: &str, many: bool, follow: bool) -> bool {
        self.all(text, many)
            .is_none_or(|all| all.iter().any(|p| self.holds_at(p, follow)))
    }

    fn holds_at(&self, path: &Path, follow: bool) -> bool {
        let to = real(path);
        if self.closed(&to) || self.home.starts_with(&to) {
            return true;
        }
        if !to.is_dir() {
            return false;
        }
        // It may be the folder around such a place, like `~/.config`.
        let known = SECRETS.iter().filter_map(|s| match s.chars().next() {
            Some('.') => Some(self.home.join(s)),
            Some('/') => Some(PathBuf::from(s)),
            _ => None,
        });
        if known
            .chain([real(self.here.own), "/proc".into()])
            .any(|k| k.starts_with(&to) && k.exists())
        {
            return true;
        }
        let fetched = |f: &&str| match f.strip_prefix("~/") {
            Some(f) => to.starts_with(self.home.join(f)),
            None => to.starts_with(f),
        };
        let look = if !to.starts_with(&self.project) {
            if FETCHED.iter().any(fetched) {
                return false;
            }
            For::Keys
        } else if follow {
            For::Links
        } else {
            return false;
        };
        let mut left = MOST_SEEN;
        self.finds(&to, look, &mut left)
    }

    /// Whether there is one below `dir`, or too much to look.
    fn finds(&self, dir: &Path, look: For, left: &mut usize) -> bool {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            *left = left.saturating_sub(1);
            if *left == 0 {
                return true;
            }
            let name = e.file_name();
            let name = name.to_string_lossy();
            let Ok(kind) = e.file_type() else { return true };
            let bad = if kind.is_symlink() {
                let to = real(&e.path());
                self.closed(&to) || self.home.starts_with(&to)
            } else {
                look == For::Keys && keeps(&name) && !EXAMPLES.contains(&&*name)
            };
            // `a ../b` in a list of names is read as two.
            let split = look == For::Links
                && name.split(char::is_whitespace).skip(1).any(|p| {
                    p.replace(['"', '\'', '\\'], "")
                        .trim_matches('.')
                        .is_empty()
                });
            if bad || split || (kind.is_dir() && self.finds(&e.path(), look, left)) {
                return true;
            }
        }
        false
    }

    /// Whether names from a list of files, put behind `before`, stay in the project.
    pub fn stays(&self, before: &str) -> bool {
        let (dir, _) = before.rsplit_once('/').unwrap_or((".", ""));
        let dir = if before.starts_with('/') && dir.is_empty() {
            "/"
        } else {
            dir
        };
        !before.starts_with('-')
            && !dir.split('/').any(|p| p == "..")
            && !patterned(dir)
            && self.all(dir, false).is_some_and(|all| {
                all.iter()
                    .all(|p| real(p).starts_with(&self.project) && !self.holds_at(p, false))
            })
    }

    /// Whether a folder in `PATH` is in the project, or depends on where the script is.
    fn is_loose(&self, dir: &Path) -> bool {
        // In the user's own folder all that they have installed is in it.
        let wide = self.home.starts_with(&self.project);
        dir.is_relative() || (!wide && real(dir).starts_with(&self.project))
    }

    fn programs(&self) -> impl Iterator<Item = &Path> {
        let path = self.here.path;
        path.split(':').filter(|_| !path.is_empty()).map(Path::new)
    }

    /// Whether the shell would take a program `name` of the project.
    pub fn stands_in(&self, name: &str) -> bool {
        self.at.iter().any(|at| {
            self.programs()
                .find(|d| at.join(d).join(name).exists())
                .is_some_and(|d| self.is_loose(d))
        })
    }

    /// Whether a program that is put into the project may stand in for another.
    pub fn may_stand_in(&self) -> bool {
        self.programs().any(|d| self.is_loose(d))
    }

    /// Whether one of the files `names` is where the script is or above, and says something with
    /// `word` in it.
    pub fn told(&self, names: &[&str], word: &str) -> bool {
        self.at.iter().flat_map(|at| at.ancestors()).any(|d| {
            names.iter().any(|n| {
                fs::read_to_string(d.join(n)).map_or_else(
                    |e| e.kind() != std::io::ErrorKind::NotFound && d.join(n).is_file(),
                    |t| t.contains(word),
                )
            })
        })
    }
}

/// Whether a tool that opens `path` would show a place where secrets are kept, by whatever name.
pub(crate) fn opens_secret(path: &str, here: Here<'_>) -> bool {
    sensitive(path) || Places::of(here, &[]).closed(Path::new(path))
}

/// A path without links, or as it is where there is nothing.
fn real(path: &Path) -> PathBuf {
    path.canonicalize()
        .unwrap_or_else(|_| PathBuf::from(tidy(&path.to_string_lossy())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn braces_are_written_out() {
        let of = |s: &str| spelled(s).unwrap().join(" ");
        assert_eq!(of("a{b,c{d,e}}f"), "abf acdf acef");
        assert_eq!(of("{a,b}/{c,d}"), "a/c a/d b/c b/d");
        assert_eq!(of("x{1..3}"), "x*");
        assert_eq!(of("{a} {b"), "{a} {b");
        assert!(spelled(&"{a,b}".repeat(9)).is_none());
    }

    #[test]
    fn a_way_around_is_the_same_place() {
        for s in ["~/.config//gh/x", "a/.config/./gh", "/.config/x/../gh"] {
            assert!(sensitive(s), "{s}");
        }
        assert!(!sensitive("a/../b") && !sensitive("https://example.com/a"));
        assert_eq!(tidy("/a/./b//../c"), "/a/c");
        assert_eq!(tidy("../../a"), "../../a");
        for (p, s) in [("[a-z]b", "xb"), ("a[]x]?", "a]b"), ("a[b", "a[b")] {
            assert!(fits(&loosen(p), s), "{p}");
        }
    }
}
