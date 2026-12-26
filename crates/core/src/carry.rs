//! A session goes from one machine to another. What belongs to it is looked together on the one, put
//! into a single file, and carried by a front end to the other, where it is laid out beside what is
//! there. Until all of that is there and checked, nothing is changed on the first machine, and
//! nothing shows on the second; and at no time do both have one that can be gone on with.
//!
//! All of it reads and writes many files, so it is called on threads for that.

mod git;
mod look;
mod pack;
mod place;
#[cfg(test)]
mod tests;
mod words;

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

pub use look::{look, room};
pub use pack::{is_same, pack, read_parcel};
pub use place::{begin_part, left_at, place, settle, write_part};

use self::git::Stands;

/// The one way that a parcel is laid out so far.
const FORMAT: u32 = 1;
/// How long what is left of a move that was broken off stays, to go on with it.
const STAYS: Duration = Duration::from_secs(3 * 86_400);

/// What is in a parcel. It stands at the end of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Index {
    format: u32,
    /// The session that was asked for.
    session: String,
    host: String,
    system: String,
    home: String,
    folder: String,
    sessions: Vec<Packed>,
    roots: Vec<Root>,
    parts: Vec<Part>,
    /// Its models come from a provider of the user's own.
    own_provider: bool,
    /// What was named and stayed, so that the agent isn't surprised.
    left: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Packed {
    id: String,
    /// Which of the roots it works in, and where in there.
    root: usize,
    within: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Root {
    path: String,
    space: bool,
    bare: bool,
    plots: Vec<Laid>,
}

/// A folder with its files as they were when it was packed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Laid {
    at: String,
    /// The tree of its files, without those that are in parts of their own.
    tree: String,
    /// The tree with those that stayed, to know whether it is still the same.
    whole: String,
    /// Files that are too large for a tree, by their paths.
    large: Vec<String>,
    git: Option<Stands>,
    /// It is a further checkout of the repository of that plot.
    of: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    /// A file of cheaphand's record of a session, and of the runtime's.
    Record {
        session: String,
        path: String,
    },
    Talk {
        session: String,
        path: String,
    },
    /// A picture or the like that a front end had sent.
    Received {
        name: String,
    },
    /// Objects for the repository of a plot, and for its copies of files.
    Objects {
        root: usize,
        plot: usize,
    },
    Copies {
        root: usize,
        at: String,
    },
    GitIndex {
        root: usize,
        plot: usize,
    },
    /// A file as it is, or where a link leads.
    File {
        root: usize,
        plot: usize,
        path: String,
        mode: u32,
        large: bool,
    },
    Link {
        root: usize,
        plot: usize,
        path: String,
    },
    /// A file that the repository has as it is.
    Blob {
        root: usize,
        plot: usize,
        path: String,
        mode: u32,
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Part {
    what: What,
    at: u64,
    len: u64,
}

/// How the folders were when a session left them, in its own folder. If they are still like that when
/// it comes back, nobody would lose anything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Left {
    plots: Vec<LeftPlot>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct LeftPlot {
    path: String,
    tree: String,
    head: String,
    branch: String,
}

/// Where a parcel is while it is made or comes in.
fn moves(home: &Path) -> PathBuf {
    home.join("moves")
}

/// The folder of the parcel `id`, which is a plain name.
fn dir_of(home: &Path, id: &str) -> Result<PathBuf, String> {
    if is_plain(id) {
        Ok(moves(home).join(id))
    } else {
        Err(format!("{id:?} names no move"))
    }
}

/// Whether a name can only mean something in the folder that it is looked for in.
fn is_plain(name: &str) -> bool {
    let ok = |c: char| c.is_ascii_alphanumeric() || "-_".contains(c);
    !name.is_empty() && name.len() <= 100 && name.chars().all(ok)
}

/// The folder `at` in `root`, or that itself.
fn in_root(root: &Path, at: &str) -> PathBuf {
    // Joined with nothing it would end with a slash, and be another one by its name.
    if at.is_empty() {
        root.to_owned()
    } else {
        root.join(at)
    }
}

/// A path that stays below the folder that it is looked for in, and out of Git's own.
fn is_below(path: &str) -> bool {
    let p = Path::new(path);
    let plain = |c: Component| match c {
        Component::Normal(n) => !n.to_string_lossy().contains('\0'),
        _ => false,
    };
    !path.is_empty() && p.components().all(plain)
}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> String {
    let path = path.display().to_string();
    move |e| format!("{path}: {}", crate::store::in_words(&e))
}

/// Held while something is laid out, taken up or taken away, which mustn't happen at once.
fn hold() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Forgets what a move of a session left behind here, whichever end of it this was.
pub fn drop_moves(home: &Path, session: &str) {
    for e in fs::read_dir(moves(home)).into_iter().flatten().flatten() {
        let dir = e.path();
        if pack::is_of(&dir, session) || place::is_of(&dir, session) {
            drop_move(home, &e.file_name().to_string_lossy());
        }
    }
}

/// The same only for what is laid out here and was never taken up.
fn drop_waiting(home: &Path, session: &str) {
    for e in fs::read_dir(moves(home)).into_iter().flatten().flatten() {
        if place::waits(&e.path()) && place::is_of(&e.path(), session) {
            drop_move(home, &e.file_name().to_string_lossy());
        }
    }
}

/// The same for one that is known by its parcel.
pub fn drop_move(home: &Path, id: &str) {
    let _held = hold();
    if let Ok(dir) = dir_of(home, id) {
        place::undo(home, &dir);
        let _ = fs::remove_dir_all(dir);
    }
}

/// Forgets those that nobody went on with.
pub fn sweep_moves(home: &Path) {
    for e in fs::read_dir(moves(home)).into_iter().flatten().flatten() {
        let changed = e.metadata().and_then(|m| m.modified());
        let old = changed.is_ok_and(|t| age(t) > STAYS);
        // One that is laid out waits for its word, however long that takes.
        if old && !place::waits(&e.path()) {
            drop_move(home, &e.file_name().to_string_lossy());
        }
    }
}

fn age(t: SystemTime) -> Duration {
    t.elapsed().unwrap_or_default()
}

/// What a person calls this machine, and what kind it is.
fn this() -> (String, String) {
    let u = rustix::system::uname();
    let name = u.nodename().to_string_lossy();
    let name = name.split('.').next().unwrap_or_default().to_owned();
    let system = if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    };
    (name, system.to_owned())
}
