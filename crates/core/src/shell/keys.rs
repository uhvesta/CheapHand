//! Files of the project that keys and passwords are kept in, like `.env`, and which of them a
//! search would show. A search that shows none runs without a question; one that would is given
//! back with their names, for the model to leave them out.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::find::Find;
use super::ignored::{Ignored, Kept as Heeded};
use super::index::entries;
use super::places::{Around, Kept, Places, patterned, real};
use super::search::{Given, Search, Start, Tool};
use super::specs::{Ask, Specs};

/// Most entries that are looked at for one command. A search itself takes longer to go through them.
const MOST_SEEN: usize = 300_000;
/// Folders full of what others wrote, or of what was built. Keys and certificates in there are
/// nobody's, unless their name says what they are.
const OTHERS: [&str; 7] = [
    ".venv",
    "__pycache__",
    "bazel-out",
    "dist-newstyle",
    "node_modules",
    "target",
    "vendor",
];
/// What to go by where there is too much to look at.
const USUAL: [&str; 9] = [
    ".env*",
    ".npmrc",
    "*.key",
    "*.p12",
    "*.pem",
    "credentials*",
    "id_ed25519*",
    "id_rsa*",
    "secrets.*",
];
/// Links from link to link are followed this far, and to one folder this often: there may be
/// thousands of them, and each leads to more.
const MOST_LINKS: usize = 4;
const MOST_WAYS: usize = 3;
/// Most of these files that are told apart in one search.
const MOST_FOUND: usize = 500;
/// Most names in what the model is told, and most patterns that leave them out.
const MOST_TOLD: usize = 8;
const MOST_LEFT: usize = 12;

/// Such a file, by its path from the folder that is searched.
#[derive(Debug, Clone)]
struct Key {
    at: String,
    /// Nothing else has such a name.
    sure: bool,
    /// It only leads to one.
    link: bool,
}

/// Where links lead.
#[derive(Debug, Default)]
struct Led {
    keys: Vec<Key>,
    /// Those to folders.
    dirs: Vec<(String, PathBuf)>,
}

/// What is below a folder.
#[derive(Debug, Default)]
struct Seen {
    keys: Vec<Key>,
    /// Folders of [`OTHERS`], which weren't gone into.
    others: Vec<String>,
    links: Vec<String>,
    /// Those of them that count, once somebody asks: where each leads takes a while to find out.
    led: OnceCell<Led>,
    /// Folders with a `.gitignore` or the like.
    heeds: Vec<PathBuf>,
}

/// What a search is, and by which rules it goes.
#[derive(Debug, Clone, Copy)]
pub(super) enum What {
    Search(Tool),
    /// `find`, whose names are read.
    Find,
    /// `git diff` between folders.
    Folders,
    Git(Ask),
}

/// Files that would have been shown, and how to leave them out.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    pub names: Vec<String>,
    pub leave_out: Vec<String>,
}

/// What was seen of a project, for as long as one command is judged. That asks about the same files
/// more than once.
#[derive(Debug, Default)]
pub(crate) struct Look {
    seen: RefCell<HashMap<PathBuf, Rc<Seen>>>,
    entries: Cell<usize>,
    tracked: OnceCell<Option<Vec<Key>>>,
    heeded: Heeded,
}

impl Look {
    #[cfg(test)]
    pub fn kept() -> &'static Self {
        Box::leak(Box::default())
    }
}

pub(super) struct Keys<'a> {
    look: &'a Look,
    shown: RefCell<Shown>,
}

/// How a search goes through folders.
struct Way<'a> {
    /// It goes after links, with how often it went into each folder.
    follow: bool,
    been: RefCell<HashMap<PathBuf, usize>>,
    /// But not after those among what others wrote.
    own: bool,
    /// Links to such files count too.
    links: bool,
    enters: &'a dyn Fn(&str, &Seen) -> bool,
    takes: &'a dyn Fn(&str, bool, &Seen) -> bool,
}

impl<'a> Keys<'a> {
    pub fn new(look: &'a Look) -> Self {
        Self {
            look,
            shown: RefCell::default(),
        }
    }

    fn below(&self, places: &Places<'_>, dir: &Path) -> Rc<Seen> {
        if let Some(s) = self.look.seen.borrow().get(dir) {
            return s.clone();
        }
        let own = dir.strip_prefix(places.project());
        let around = match own {
            Ok(own) => Around::of(&own.to_string_lossy()),
            Err(_) => Around::default(),
        };
        let mut out = Seen::default();
        self.go(dir, "", &around, &mut out);
        let seen = Rc::new(out);
        self.look
            .seen
            .borrow_mut()
            .insert(dir.to_owned(), seen.clone());
        seen
    }

    fn go(&self, dir: &Path, rest: &str, around: &Around, out: &mut Seen) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            if self.look.entries.get() >= MOST_SEEN {
                return;
            }
            self.look.entries.set(self.look.entries.get() + 1);
            let name = e.file_name();
            let name = name.to_string_lossy();
            let at = match rest {
                "" => name.clone().into_owned(),
                r => format!("{r}/{name}"),
            };
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                if OTHERS.contains(&&*name) {
                    out.others.push(at);
                } else if name != ".git" {
                    self.go(&e.path(), &at, &around.below(&name), out);
                }
            } else if kind.is_file() {
                let kept = around.keeps(&name, &e.path());
                if kept != Kept::No {
                    out.keys.push(Key {
                        at,
                        sure: kept == Kept::Is,
                        link: false,
                    });
                } else if name.starts_with('.') && name.ends_with("ignore") {
                    out.heeds.push(PathBuf::from(rest));
                }
            } else if kind.is_symlink() {
                out.links.push(at);
            }
        }
    }

    /// Where the links of `seen`, which is what is below `dir`, lead.
    fn led<'s>(places: &Places<'_>, dir: &Path, seen: &'s Seen) -> &'s Led {
        seen.led.get_or_init(|| {
            let mut out = Led::default();
            for at in &seen.links {
                let to = real(&dir.join(at));
                if to.is_dir() && !places.is_wide(&to) && !places.closed(&to) {
                    out.dirs.push((at.clone(), to));
                } else if to.exists() && (to.is_dir() || places.closed(&to)) {
                    out.keys.push(Key {
                        at: at.clone(),
                        sure: true,
                        link: true,
                    });
                }
            }
            out
        })
    }

    /// Calls `found` with each such file below `dir` that is on the way.
    fn walk(
        &self,
        places: &Places<'_>,
        dir: &Path,
        (rest, others, links): (&str, bool, usize),
        way: &Way<'_>,
        found: &mut dyn FnMut(&str),
    ) {
        let seen = self.below(places, dir);
        let join = |at: &str| match rest {
            "" => at.to_owned(),
            r => format!("{r}/{at}"),
        };
        // Links among what others wrote only matter to who follows them all.
        let follow = way.follow && !(others && way.own);
        let none = Led::default();
        let led = if follow || (way.links && !others) {
            Self::led(places, dir, &seen)
        } else {
            &none
        };
        for k in seen.keys.iter().chain(&led.keys) {
            let at = join(&k.at);
            if (!others || k.sure) && (way.takes)(&at, k.link, &seen) {
                found(&at);
            }
        }
        for o in &seen.others {
            let at = join(o);
            if (way.enters)(&at, &seen) {
                self.walk(places, &dir.join(o), (&at, true, links), way, found);
            }
        }
        if follow && links < MOST_LINKS {
            for (l, to) in &led.dirs {
                let at = join(l);
                let often = way.been.borrow().get(to).copied().unwrap_or_default();
                if often < MOST_WAYS && (way.enters)(&at, &seen) {
                    way.been.borrow_mut().insert(to.clone(), often + 1);
                    self.walk(places, to, (&at, others, links + 1), way, found);
                }
            }
        }
        if rest.is_empty() && self.look.entries.get() >= MOST_SEEN {
            for u in USUAL.iter().filter(|u| (way.takes)(u, false, &seen)) {
                found(u);
            }
        }
    }

    /// Whether what `words` have a search look through holds such a file that isn't left out.
    pub fn shows(&self, places: &Places<'_>, what: What, words: &[Given<'_>]) -> bool {
        let mut all = Vec::new();
        let tool = match what {
            What::Search(tool) => tool,
            _ => Tool::Diff,
        };
        match what {
            What::Search(_) | What::Folders => {
                let s = Search::read(tool, words);
                for (named, dir) in places.searched(&s.places) {
                    let start = Start::of(&named);
                    let with = |seen: &Seen, ask: &dyn Fn(&Ignored<'_>) -> bool| {
                        ask(&Ignored {
                            kept: &self.look.heeded,
                            places,
                            dir: &dir,
                            within: &seen.heeds,
                        })
                    };
                    let way = Way {
                        follow: s.follow,
                        been: RefCell::default(),
                        own: false,
                        links: tool == Tool::Ls || tool == Tool::Fd,
                        enters: &|at, seen| with(seen, &|i| s.enters(&start, at, i)),
                        takes: &|at, _, seen| with(seen, &|i| s.takes(&start, at, i)),
                    };
                    let mut found = |at: &str| all.push(joined(places, &named, &dir, at));
                    self.walk(places, &dir, ("", false, 0), &way, &mut found);
                }
            }
            What::Find => {
                let f = Find::read(words);
                for (named, dir) in places.searched(&f.places) {
                    let way = Way {
                        follow: f.follow,
                        been: RefCell::default(),
                        own: false,
                        links: true,
                        enters: &|_, _| true,
                        takes: &|at, link, _| f.prints(&named, at, link),
                    };
                    let mut found = |at: &str| all.push(joined(places, &named, &dir, at));
                    self.walk(places, &dir, ("", false, 0), &way, &mut found);
                }
            }
            What::Git(ask) => self.of_git(places, &Specs::read(ask, places, words), ask, &mut all),
        }
        all.truncate(MOST_FOUND);
        self.tell(places, what, &all);
        !all.is_empty()
    }

    /// Those that Git has or that lie in its repository, by their paths from the top.
    fn of_git(&self, places: &Places<'_>, specs: &Specs, ask: Ask, all: &mut Vec<String>) {
        let tracked = self.look.tracked.get_or_init(|| tracked(places));
        // A link that Git has is only a text for a search, and leads to a file for who opens it.
        let links = ask != Ask::Grep;
        for k in tracked.iter().flatten() {
            if (links || !k.link) && specs.take(&k.at) {
                all.push(k.at.clone());
            }
        }
        if specs.others || tracked.is_none() {
            let way = Way {
                follow: false,
                been: RefCell::default(),
                own: false,
                links,
                enters: &|_, _| true,
                takes: &|at, _, _| specs.take(at),
            };
            let mut found = |at: &str| {
                if all.len() < MOST_FOUND && !all.iter().any(|a| a == at) {
                    all.push(at.to_owned());
                }
            };
            self.walk(places, places.project(), ("", false, 0), &way, &mut found);
        }
    }

    /// Whether a file whose path ends in `end`, which may be a pattern, is one of them, wherever in
    /// the project the folder before it is.
    pub fn ends(&self, places: &Places<'_>, end: &str) -> bool {
        let mut any = false;
        let way = Way {
            follow: true,
            been: RefCell::default(),
            own: true,
            links: true,
            enters: &|_, _| true,
            takes: &|at, _, _| super::search::may(&format!("*{end}"), &format!("/{at}")),
        };
        let mut found = |_: &str| any = true;
        self.walk(places, places.project(), ("", false, 0), &way, &mut found);
        any
    }

    /// Notes what the model has to know.
    fn tell(&self, places: &Places<'_>, what: What, all: &[String]) {
        let mut shown = self.shown.borrow_mut();
        // From below the top, Git counts a pattern from there.
        let deep = places.at().any(|p| p != places.project());
        let name = |path: &str| {
            let name = path.rsplit('/').next().unwrap_or(path);
            let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
            if name.to_lowercase().starts_with(".env") {
                format!("{}*", &name[..4])
            } else if ["key", "p12", "pem"].contains(&ending) {
                format!("*.{ending}")
            } else {
                name.to_owned()
            }
        };
        // Of a folder that is all about keys, that folder.
        let whole = |path: &str| {
            let mut around = Around::default();
            let mut dirs = path.split('/').rev().skip(1).collect::<Vec<_>>();
            while let Some(d) = dirs.pop() {
                around = around.below(d);
                if around.is_all() {
                    return Some(d.to_owned());
                }
            }
            None
        };
        let mut names: Vec<(String, bool)> = Vec::new();
        for path in all {
            if !shown.names.contains(path) {
                shown.names.push(path.clone());
            }
            let n = whole(path).map_or_else(|| (name(path), false), |d| (d, true));
            if !names.contains(&n) {
                names.push(n);
            }
        }
        if names.len() > MOST_LEFT {
            let of = |p: &String| {
                let mut parts = p.rsplit('/');
                let own = parts.next();
                parts
                    .next()
                    .or(own)
                    .map(|n| (n.to_owned(), p.contains('/')))
            };
            names = all.iter().filter_map(of).collect();
            names.sort();
            names.dedup();
        }
        if matches!(what, What::Folders) && !all.is_empty() {
            // Git has no option for that.
            shown.leave_out.push("diff -r".to_owned());
        }
        for (p, folder) in names.iter().take(MOST_LEFT) {
            let how = match (what, *folder) {
                (What::Search(Tool::Grep), true) => format!("--exclude-dir='{p}'"),
                (What::Search(Tool::Grep | Tool::Diff) | What::Folders, _) => {
                    format!("--exclude='{p}'")
                }
                (What::Search(Tool::Rg), _) => format!("-g '!{p}'"),
                (What::Search(Tool::Fd), _) => format!("-E '{p}'"),
                (What::Search(Tool::Ls), _) => format!("-I '{p}'"),
                (What::Find, false) => format!("! -name '{p}'"),
                (What::Find, true) => format!("! -path '*/{p}/*'"),
                (What::Git(_), dir) => {
                    let magic = if deep { ":(top,exclude)" } else { ":!" };
                    let end = if dir { "/*" } else { "" };
                    format!("'{magic}*{p}{end}'")
                }
            };
            if !shown.leave_out.contains(&how) {
                shown.leave_out.push(how);
            }
        }
    }

    pub fn take(&self) -> Shown {
        self.shown.take()
    }
}

impl Shown {
    /// The line that the model gets.
    pub fn told(&self) -> String {
        let mut names: Vec<&str> = self.names.iter().map(String::as_str).collect();
        let more = names.len().saturating_sub(MOST_TOLD);
        names.truncate(MOST_TOLD);
        let mut names = names.join(", ");
        if more > 0 {
            names.push_str(&format!(" and {more} more"));
        }
        format!(
            "It would show what is in {names}, where keys or passwords are kept. Leave that out with {}, or, if you need it, read that file by its name; the user is asked then.",
            self.leave_out.join(" ")
        )
    }
}

/// `at` as a path behind the folder it was found in.
fn joined(places: &Places<'_>, named: &str, dir: &Path, at: &str) -> String {
    if patterned(named) || named.contains('$') {
        let own = dir.strip_prefix(places.project()).unwrap_or(dir);
        return own.join(at).to_string_lossy().into_owned();
    }
    match named.trim_end_matches('/') {
        "" if !named.is_empty() => format!("/{at}"),
        "" | "." => at.to_owned(),
        n => format!("{n}/{at}"),
    }
}

/// Those that Git has, or `None` if that can't be told.
fn tracked(places: &Places<'_>) -> Option<Vec<Key>> {
    let top = places.project();
    let mut around: HashMap<String, Around> = HashMap::new();
    let mut out = Vec::new();
    for e in entries(top)? {
        let (dirs, name) = e.name.rsplit_once('/').unwrap_or(("", &e.name));
        let path = top.join(&e.name);
        let kept = if e.link {
            let closed = path.exists() && places.closed(&path);
            if closed { Kept::Is } else { Kept::No }
        } else {
            if !around.contains_key(dirs) {
                around.insert(dirs.to_owned(), Around::of(dirs));
            }
            around[dirs].keeps(name, &path)
        };
        let others = dirs.split('/').any(|d| OTHERS.contains(&d));
        if kept == Kept::Is || (kept == Kept::May && !others) {
            out.push(Key {
                at: e.name,
                sure: kept == Kept::Is,
                link: e.link,
            });
        }
    }
    Some(out)
}
