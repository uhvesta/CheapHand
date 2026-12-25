//! What `.gitignore` and its kind say, by which `rg` and `fd` go: they leave out files that it names,
//! and show hidden ones that it brings back with a `!`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::places::Places;
use super::search::{Glob, may};

/// The files that say so, wherever they are.
const FILES: [&str; 4] = [".gitignore", ".ignore", ".rgignore", ".fdignore"];

/// The patterns of one folder: what they leave out, and what they bring back.
#[derive(Debug, Default)]
struct Said {
    out: Vec<Glob>,
    back: Vec<String>,
}

fn read(files: &[PathBuf]) -> Said {
    let mut all = Said::default();
    for f in files {
        // Only Git's own is heeded by both programs.
        let both = f.ends_with(".gitignore");
        for l in fs::read_to_string(f).unwrap_or_default().lines() {
            if let Some(back) = l.strip_prefix('!') {
                let name = back.trim_end().trim_end_matches('/');
                let name = name.rsplit('/').next().unwrap_or(name);
                all.back.push(name.to_owned());
            } else if both {
                all.out.extend(Glob::read(l, false));
            }
        }
    }
    all
}

/// What was read, for as long as one command is looked at.
#[derive(Debug, Default)]
pub(super) struct Kept {
    of: RefCell<HashMap<PathBuf, Rc<Said>>>,
    /// The file of the user's own that Git goes by everywhere.
    own: RefCell<Option<Rc<Said>>>,
}

impl Kept {
    fn of(&self, dir: &Path) -> Rc<Said> {
        if let Some(s) = self.of.borrow().get(dir) {
            return s.clone();
        }
        let mut files: Vec<_> = FILES.iter().map(|f| dir.join(f)).collect();
        files.push(dir.join(".git/info/exclude"));
        let said = Rc::new(read(&files));
        self.of.borrow_mut().insert(dir.to_owned(), said.clone());
        said
    }

    fn own(&self, home: &Path) -> Rc<Said> {
        let make = || {
            let mut files = ["git", "fd"].map(|d| home.join(".config").join(d).join("ignore"));
            let mut files: Vec<_> = files.iter_mut().map(std::mem::take).collect();
            for c in [".gitconfig", ".config/git/config"] {
                let text = fs::read_to_string(home.join(c)).unwrap_or_default();
                for (key, to) in text.lines().filter_map(|l| l.split_once('=')) {
                    if key.trim().eq_ignore_ascii_case("excludesfile") {
                        let to = to.trim().trim_matches('"');
                        files.push(home.join(to.strip_prefix("~/").unwrap_or(to)));
                    }
                }
            }
            Rc::new(read(&files))
        };
        self.own.borrow_mut().get_or_insert_with(make).clone()
    }
}

/// The same for what is below one folder.
pub(super) struct Ignored<'a> {
    pub kept: &'a Kept,
    pub places: &'a Places<'a>,
    pub dir: &'a Path,
    /// Folders below it that hold such files.
    pub within: &'a [PathBuf],
}

impl Ignored<'_> {
    /// Whether the file or `folder` that is at `at` from there is left out for sure.
    pub fn leaves_out(&self, at: &str, name: &str, folder: bool) -> bool {
        if self.may_bring_back(name) {
            return false;
        }
        let path = self.dir.join(at);
        let top = self.places.project();
        let mut dirs = path.ancestors().skip(1);
        // Without a repository `.gitignore` says nothing, and one within has its own.
        let mut out = false;
        loop {
            let Some(d) = dirs.next().filter(|d| d.starts_with(top)) else {
                return false;
            };
            let said = self.kept.of(d);
            let from = path.strip_prefix(d).unwrap_or(&path).to_string_lossy();
            out |= said.out.iter().any(|g| g.surely(Some(&from), name, folder));
            if d.join(".git").exists() {
                return out && d == top;
            }
        }
    }

    /// Whether `name`, a hidden one, may be shown because a `!` is in front of it somewhere.
    pub fn may_bring_back(&self, name: &str) -> bool {
        let back = |s: &Said| s.back.iter().any(|b| may(b, name));
        self.dir.ancestors().any(|d| back(&self.kept.of(d)))
            || self
                .within
                .iter()
                .any(|d| back(&self.kept.of(&self.dir.join(d))))
            || back(&self.kept.own(self.places.home()))
    }
}
