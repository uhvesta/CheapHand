//! Where the names in a checkout's code are defined, and where they are used, read by the same
//! parts that review-base reads them with. It runs in a process of its own, `cheaphand names`, that
//! the server asks line by line: code of all kinds is read here, and what goes wrong with it is
//! not to take the sessions along. Nothing is read before somebody goes to a definition.

mod scan;
mod uh;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, SystemTime};

use cheaphand_core::project_files;
use rb_names::Index;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::scan::Symbol;

/// The process ends once nobody asked for this long, and what it holds is free again.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// A longer file was made by a program, and nobody goes to names in it.
const LONGEST: u64 = 2 << 20;
/// The most uses that are listed.
const MOST_USES: usize = 300;
/// The most definitions that are told by name.
const MOST: usize = 60_000;

/// Files that are other than on the disk: with this text, or not there at all.
type Over = BTreeMap<String, Option<String>>;

#[derive(Debug, Deserialize)]
struct Ask {
    root: PathBuf,
    /// `names`, `uses` or `symbols`.
    get: String,
    #[serde(default)]
    over: Over,
    /// The files whose names are wanted.
    #[serde(default)]
    paths: Vec<String>,
    /// The definition whose uses are wanted.
    #[serde(default)]
    path: String,
    #[serde(default)]
    line: u32,
    #[serde(default)]
    col: u32,
    /// Whether uh is to be asked about the languages that are not read here.
    #[serde(default)]
    uh: bool,
    /// The file with the name that the definitions are wanted for.
    #[serde(default)]
    about: String,
}

/// A file as it was when it was read.
type Seen = (String, Option<SystemTime>, u64);

/// A checkout, read once for each state of its files.
struct Read {
    root: PathBuf,
    over: Over,
    seen: Vec<Seen>,
    index: Index,
    symbols: HashMap<bool, (Value, String)>,
}

/// The code files of a checkout as they are now. What Git ignores isn't among them, and neither are
/// links, which could lead anywhere.
fn look(root: &Path) -> Vec<Seen> {
    let wanted = |p: &String| rb_names::wants(p) || scan::reads(p);
    let all = project_files(root).into_iter().filter(wanted);
    let known = all.filter_map(|p| {
        let m = fs::symlink_metadata(root.join(&p)).ok()?;
        (m.is_file() && m.len() <= LONGEST).then(|| (p, m.modified().ok(), m.len()))
    });
    known.collect()
}

/// The text as the pages show it, where a tab is four spaces.
fn shown(text: &str) -> String {
    text.replace('\t', "    ")
}

/// The column in the text as it is shown.
fn column(line: &str, col: u32) -> u32 {
    let to = (col as usize).min(line.len());
    col + 3 * line.as_bytes()[..to]
        .iter()
        .filter(|b| **b == b'\t')
        .count() as u32
}

/// The lines of the files that have tabs, where columns are elsewhere than they show.
struct Lines<'a> {
    of: &'a Read,
    known: HashMap<String, Option<Vec<String>>>,
}

impl Lines<'_> {
    fn column(&mut self, path: &str, line: u32, col: u32) -> u32 {
        let lines = self.known.entry(path.to_owned()).or_insert_with(|| {
            let text = self.of.text(path).filter(|t| t.contains('\t'))?;
            Some(text.lines().map(str::to_owned).collect())
        });
        let line = lines
            .as_ref()
            .and_then(|l| l.get((line as usize).checked_sub(1)?));
        line.map_or(col, |l| column(l, col))
    }
}

impl Read {
    fn new(root: &Path, over: Over, seen: Vec<Seen>) -> Self {
        let mut files: Vec<(String, String)> = Vec::new();
        for (path, ..) in &seen {
            if over.contains_key(path) || !rb_names::wants(path) {
                continue;
            }
            if let Ok(text) = fs::read_to_string(root.join(path)) {
                files.push((path.clone(), text));
            }
        }
        for (path, text) in &over {
            if let Some(text) = text.as_ref().filter(|_| rb_names::wants(path)) {
                files.push((path.clone(), text.clone()));
            }
        }
        Self {
            root: root.to_owned(),
            index: Index::new(files),
            over,
            seen,
            symbols: HashMap::new(),
        }
    }

    /// A file's text, if it is one of those that were read.
    fn text(&self, path: &str) -> Option<String> {
        if let Some(over) = self.over.get(path) {
            return over.clone();
        }
        self.seen.iter().find(|s| s.0 == path)?;
        fs::read_to_string(self.root.join(path)).ok()
    }

    /// All files there are, those that are other than on the disk included.
    fn paths(&self) -> Vec<&str> {
        let there = self.seen.iter().map(|s| s.0.as_str());
        let mut all: Vec<&str> = there.filter(|p| !self.over.contains_key(*p)).collect();
        let more = self.over.iter().filter(|o| o.1.is_some());
        all.extend(more.map(|o| o.0.as_str()));
        all
    }

    /// The names in some files, each with the places it is defined at.
    fn names(&self, paths: &[String]) -> Value {
        let mut lines = Lines {
            of: self,
            known: HashMap::new(),
        };
        let mut places = Vec::new();
        let mut known: HashMap<(String, u32, u32), usize> = HashMap::new();
        let mut files = serde_json::Map::new();
        for path in paths {
            if !rb_names::reads(path) || !self.index.paths().any(|p| p == path) {
                continue;
            }
            let mut rows = Vec::new();
            for n in self.index.names(path) {
                let mut to = Vec::new();
                for d in &n.answer.to {
                    let at = self.index.place(*d);
                    let col = lines.column(&at.path, at.line, at.col);
                    let key = (at.path.clone(), at.line, col);
                    let next = known.len();
                    let i = *known.entry(key).or_insert(next);
                    if i == next {
                        places.push(json!([at.path, at.line, col, at.kind.as_str(), at.name]));
                    }
                    to.push(i);
                }
                let how = match (n.answer.outside, n.answer.guess) {
                    (true, _) => 2,
                    (_, true) => 1,
                    _ => 0,
                };
                let col = lines.column(path, n.line, n.col);
                rows.push(json!([n.line, col, n.len, how, to]));
            }
            files.insert(path.clone(), rows.into());
        }
        json!({"places": places, "files": files})
    }

    /// The lines that use a definition. Only files that have its name are looked into.
    fn uses(&self, path: &str, line: u32, col: u32) -> Value {
        let mut lines = Lines {
            of: self,
            known: HashMap::new(),
        };
        let own = self.index.names(path);
        let is = |n: &&rb_names::Name| n.line == line && lines.column(path, line, n.col) == col;
        let name = own.iter().find({
            let mut is = is;
            move |n| is(n)
        });
        let text = self.text(path).unwrap_or_default();
        let word = name.and_then(|n| {
            let l = text.lines().nth((line as usize).checked_sub(1)?)?;
            Some((
                l.get(n.col as usize..(n.col + n.len) as usize)?.to_owned(),
                n.col,
            ))
        });
        let Some((word, real)) = word else {
            return json!({"count": 0, "uses": []});
        };
        let mut paths: Vec<&str> = self.index.paths().collect();
        // Its own file first.
        paths.sort_by_key(|p| (*p != path, *p));
        let (mut count, mut uses) = (0, Vec::new());
        for file in paths {
            let Some(text) = self.text(file).filter(|t| t.contains(&word)) else {
                continue;
            };
            let all: Vec<&str> = text.lines().collect();
            for n in self.index.names(file) {
                let itself = file == path && n.line == line && n.col == real;
                if n.answer.guess || n.answer.outside || itself {
                    continue;
                }
                let is = n.answer.to.iter().any(|d| {
                    let at = self.index.place(*d);
                    at.path == path && at.line == line && at.col == real
                });
                if !is {
                    continue;
                }
                count += 1;
                if uses.len() < MOST_USES {
                    let l = all.get(n.line as usize - 1).copied().unwrap_or_default();
                    uses.push(json!({
                        "path": file, "line": n.line, "col": column(l, n.col), "len": n.len,
                        "text": shown(l),
                    }));
                }
            }
        }
        json!({"count": count, "uses": uses})
    }

    /// Every definition by its name, for code that isn't read name by name.
    /// Why uh told nothing is only said where it would have been of use.
    fn symbols(&mut self, uh: bool, about: &str) -> Value {
        let (v, failed) = self.symbols.remove(&uh).unwrap_or_else(|| self.gather(uh));
        let mut said = v.clone();
        if uh::reads(about) {
            said["failed"] = failed.as_str().into();
        }
        self.symbols.insert(uh, (v, failed));
        said
    }

    fn gather(&self, uh: bool) -> (Value, String) {
        let mut all: Vec<Symbol> = Vec::new();
        let mut others = Vec::new();
        for path in self.paths() {
            if rb_names::reads(path) {
                all.extend(self.index.listed(path).into_iter().map(|l| {
                    Symbol {
                        qualified: [&l.owners[..], std::slice::from_ref(&l.place.name)]
                            .concat()
                            .join("::"),
                        name: l.place.name,
                        kind: l.word.to_owned(),
                        file: path.to_owned(),
                        line: l.place.line,
                        end: l.end,
                    }
                }));
            } else if scan::reads(path) {
                others.push(path.to_owned());
            }
        }
        // uh reads whole folders, as they are on the disk.
        let asks = uh && self.over.is_empty() && others.iter().any(|p| uh::reads(p));
        let mut failed = String::new();
        let mut refs = Vec::new();
        if asks {
            match uh::index(&self.root) {
                Ok(found) => {
                    let theirs: HashSet<&str> = others.iter().map(String::as_str).collect();
                    let mut at = HashMap::new();
                    for (i, s) in found.symbols.into_iter().enumerate() {
                        if theirs.contains(s.file.as_str()) {
                            at.insert(i, all.len());
                            all.push(s);
                        }
                    }
                    for mut r in found.refs {
                        r.to = r.to.iter().filter_map(|t| at.get(t).copied()).collect();
                        if !r.to.is_empty() {
                            refs.push(r);
                        }
                    }
                }
                Err(why) => failed = why,
            }
        }
        let read: HashSet<String> = all.iter().map(|s| s.file.clone()).collect();
        for path in others.iter().filter(|p| !read.contains(*p)) {
            all.extend(scan::scan(path, &self.text(path).unwrap_or_default()));
        }
        // What is told of has to be there.
        all.truncate(MOST);
        refs.retain_mut(|r| {
            r.to.retain(|t| *t < all.len());
            !r.to.is_empty()
        });
        let source = if refs.is_empty() { "scan" } else { "uh" };
        let v = json!({
            "source": source, "uh": uh, "failed": "", "symbols": all, "refs": refs,
        });
        (v, failed)
    }
}

/// Answers questions about checkouts. It keeps a checkout as it is now, and as it was before the
/// changes that are looked at.
#[derive(Default)]
pub struct Names {
    kept: Vec<Read>,
}

impl Names {
    pub fn answer(&mut self, ask: Value) -> Value {
        let ask: Ask = match serde_json::from_value(ask) {
            Ok(a) => a,
            Err(e) => return json!({"error": format!("{e}")}),
        };
        let seen = look(&ask.root);
        let is = |r: &Read| r.root == ask.root && r.over == ask.over && r.seen == seen;
        let at = self.kept.iter().position(is);
        let mut read = match at {
            Some(i) => self.kept.remove(i),
            None => {
                // One of another state is of no use any more, and takes room.
                let bare = ask.over.is_empty();
                let same = |r: &Read| r.root == ask.root && r.over.is_empty() == bare;
                self.kept.retain(|r| !same(r));
                Read::new(&ask.root, ask.over, seen)
            }
        };
        let v = match ask.get.as_str() {
            "names" => read.names(&ask.paths),
            "uses" => read.uses(&ask.path, ask.line, ask.col),
            "symbols" => read.symbols(ask.uh, &ask.about),
            other => json!({"error": format!("Nothing is known of \"{other}\".")}),
        };
        self.kept.push(read);
        if self.kept.len() > 2 {
            self.kept.remove(0);
        }
        v
    }
}

/// `cheaphand names`: a question on each line of the input, and its answer on a line of the output.
pub fn serve() -> std::io::Result<()> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { return };
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    let mut names = Names::default();
    let mut out = std::io::stdout().lock();
    loop {
        let line = match rx.recv_timeout(IDLE) {
            Ok(l) => l,
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return Ok(()),
        };
        let v = match serde_json::from_str(&line) {
            Ok(ask) => names.answer(ask),
            Err(e) => json!({"error": format!("{e}")}),
        };
        writeln!(out, "{v}")?;
        out.flush()?;
    }
}

#[cfg(test)]
mod tests;
