//! Takes a parcel in and lays it out: first the folders, then the sessions, which nobody sees before
//! the other machine has let go of them. What was here and is changed can be put back.

use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use cheaphand_protocol::{How, Needs, Parcel, Permissions, Placed, Room, RoomRoot, Verdict};
use cheaphand_text::{bytes, tilde};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::look::{models_gone, real_home};
use super::pack::{GONE, LEFT, hex, made_of};
use super::words::{Moved, copy_talk, notes, put, workspace};
use super::{
    FORMAT, Index, Laid, Left, LeftPlot, Part, What, dir_of, git, hold, in_root, io_at, is_below,
    is_plain, this,
};
use crate::config::{Config, Env, write_whole};
use crate::elsewhere::kept_in;
use crate::kit::Kit;
use crate::snapshot::Shadow;
use crate::spaces::make_space;
use crate::store::{SessionInfo, load_about, load_session, session_dir};

const PART: &str = "part";
const PARCEL: &str = "parcel.json";
const STATE: &str = "state.json";

/// What was done here so far, written down before it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// All of it is laid out, and only waits for the word.
    done: bool,
    ids: Vec<String>,
    /// Where the runtime's records lie until then.
    talks: PathBuf,
    /// Folders that weren't there.
    made: Vec<PathBuf>,
    changed: Vec<Changed>,
    /// What was said once it was.
    placed: Placed,
    /// How each folder was when it was laid out.
    stood: Vec<(PathBuf, String)>,
}

/// A checkout that was here, as it was.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Changed {
    path: PathBuf,
    git: Option<git::Before>,
    tree: String,
    /// Its index, in the folder of the move.
    index: Option<PathBuf>,
    /// What its tree says nothing of, since it is too large for one or Git ignores it: what came,
    /// with the folders made for that, and where in the folder of the move lies what was there.
    came: Vec<(PathBuf, Option<PathBuf>)>,
}

fn state(dir: &Path) -> Option<State> {
    serde_json::from_slice(&fs::read(dir.join(STATE)).ok()?).ok()
}

fn save(dir: &Path, s: &State) -> Result<(), String> {
    let text = serde_json::to_string(s).map_err(|e| e.to_string())?;
    write_whole(&dir.join(STATE), &text).map_err(io_at(dir))
}

/// Whether what lies in this folder of a move only waits for the word.
pub(super) fn waits(dir: &Path) -> bool {
    state(dir).is_some_and(|s| s.done)
}

/// Whether a folder of a move has this session, which is laid out or was to be.
pub(super) fn is_of(dir: &Path, session: &str) -> bool {
    let p = fs::read(dir.join(PARCEL)).ok();
    let p = p.and_then(|t| serde_json::from_slice::<Parcel>(&t).ok());
    p.is_some_and(|p| p.session == session)
}

/// Makes room for a parcel, and says how much of it is here from an earlier time.
///
/// # Errors
/// Says to the user why there is none.
pub fn begin_part(home: &Path, p: &Parcel) -> Result<u64, String> {
    let dir = dir_of(home, &p.id)?;
    let mut make = DirBuilder::new();
    make.recursive(true).mode(0o700);
    make.create(&dir).map_err(io_at(&dir))?;
    let at = dir.join(PARCEL);
    let had = fs::read(&at).ok();
    let had: Option<Parcel> = had.and_then(|t| serde_json::from_slice(&t).ok());
    let part = dir.join(PART);
    let len = fs::metadata(&part).map_or(0, |m| m.len());
    if had.as_ref() == Some(p) && len <= p.bytes {
        return Ok(len);
    }
    if let Ok(v) = rustix::fs::statvfs(&dir) {
        let free = v.f_bavail.saturating_mul(v.f_frsize);
        // Once as it comes, and once laid out.
        if free < p.bytes.saturating_mul(2) {
            let _ = fs::remove_dir_all(&dir);
            return Err(format!(
                "It takes {}, and the disk there has {} left",
                bytes(p.bytes.saturating_mul(2)),
                bytes(free)
            ));
        }
    }
    let text = serde_json::to_string(p).map_err(|e| e.to_string())?;
    let new = File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&part);
    new.map_err(io_at(&part))?;
    write_whole(&at, &text).map_err(io_at(&at))?;
    Ok(0)
}

/// Adds a piece that belongs at `at`, and says how much there is then. One that was here before
/// changes nothing.
///
/// # Errors
/// If it can't be written, or something before it is missing.
pub fn write_part(home: &Path, id: &str, at: u64, data: &[u8]) -> Result<u64, String> {
    let path = dir_of(home, id)?.join(PART);
    let add = || -> io::Result<Option<u64>> {
        let mut f = File::options().append(true).open(&path)?;
        let len = f.metadata()?.len();
        if at > len {
            return Ok(None);
        }
        let skip = (len - at).min(data.len() as u64) as usize;
        f.write_all(&data[skip..])?;
        Ok(Some(len + (data.len() - skip) as u64))
    };
    match add().map_err(io_at(&path))? {
        Some(len) => Ok(len),
        None => Err("A piece of it is missing".to_owned()),
    }
}

/// Reads what is in the parcel, once it is known to be whole.
fn open(dir: &Path) -> Result<(File, Index), String> {
    let gone = || "What came is gone".to_owned();
    let p = fs::read(dir.join(PARCEL)).map_err(|_| gone())?;
    let p: Parcel = serde_json::from_slice(&p).map_err(|_| gone())?;
    let mut f = File::open(dir.join(PART)).map_err(|_| gone())?;
    let mut sum = Sha256::new();
    let len = io::copy(&mut f, &mut sum).map_err(io_at(dir))?;
    if len != p.bytes || hex(&sum.finalize()) != p.sum {
        // Going on with it would bring the same.
        let _ = fs::remove_file(dir.join(PARCEL));
        return Err("What came isn't what was sent. Try it again".to_owned());
    }
    let mut read = || -> io::Result<Vec<u8>> {
        let mut at = [0; 8];
        f.seek(SeekFrom::End(-8))?;
        f.read_exact(&mut at)?;
        let at = u64::from_be_bytes(at);
        f.seek(SeekFrom::Start(at))?;
        let mut text = vec![0; len.saturating_sub(at).saturating_sub(8) as usize];
        f.read_exact(&mut text)?;
        Ok(text)
    };
    let text = read().map_err(|_| "What came can't be read".to_owned())?;
    let index: Index =
        serde_json::from_slice(&text).map_err(|e| format!("What came can't be read: {e}"))?;
    check(&index, len)?;
    Ok((f, index))
}

/// Everything in it has to stay in the places that are meant for it, whatever the other machine is.
fn check(index: &Index, len: u64) -> Result<(), String> {
    if index.format != FORMAT {
        return Err(
            "It was packed by another version of cheaphand. Bring both up to date".to_owned(),
        );
    }
    let wrong = |what: &str| Err(format!("What came names {what:?}, which can't be"));
    let has = |id: &String| index.sessions.iter().any(|s| s.id == *id);
    for s in &index.sessions {
        if !is_plain(&s.id) || s.root >= index.roots.len() {
            return wrong(&s.id);
        }
        if !s.within.is_empty() && !is_below(&s.within) {
            return wrong(&s.within);
        }
    }
    let plot = |r: &usize, p: &usize| {
        index
            .roots
            .get(*r)
            .is_some_and(|r| r.plots.get(*p).is_some())
    };
    let odd = |path: &str| {
        let git = |c: &str| c.eq_ignore_ascii_case(".git");
        !is_below(path) || path.split('/').any(git)
    };
    for r in &index.roots {
        for (i, p) in r.plots.iter().enumerate() {
            if !p.at.is_empty() && odd(&p.at) || p.of.is_some_and(|o| o >= i) {
                return wrong(&p.at);
            }
        }
    }
    for p in &index.parts {
        if p.at.checked_add(p.len).is_none_or(|end| end > len) {
            return Err("What came can't be read".to_owned());
        }
        let ok = match &p.what {
            What::Record { session, path } | What::Talk { session, path } => {
                has(session) && is_below(path)
            }
            What::Received { name } => {
                is_below(name) && !name.contains('/') && !name.starts_with('.')
            }
            What::Objects { root, plot: n } | What::GitIndex { root, plot: n } => plot(root, n),
            What::Copies { root, at } => {
                index.roots.get(*root).is_some() && (at.is_empty() || is_below(at))
            }
            What::File {
                root,
                plot: n,
                path,
                ..
            }
            | What::Link {
                root,
                plot: n,
                path,
            }
            | What::Blob {
                root,
                plot: n,
                path,
                ..
            } => {
                // A checkout's own `.git` is Git's to write; one in a folder that was picked isn't.
                plot(root, n) && is_below(path) && !path.to_lowercase().starts_with(".git/")
            }
        };
        if !ok {
            return wrong(&format!("{:?}", p.what));
        }
    }
    Ok(())
}

/// A parcel that is laid out.
struct Laying<'a> {
    home: &'a Path,
    dir: PathBuf,
    file: File,
    index: Index,
    state: State,
    notes: Vec<String>,
    user_home: String,
}

/// Lays out the parcel `id` as `room` says. The sessions wait for [`settle`].
///
/// # Errors
/// Says to the user why it can't be, and then all is as it was.
pub fn place(home: &Path, env: &Env, id: &str, room: &Room) -> Result<Placed, String> {
    let dir = dir_of(home, id)?;
    let _held = hold();
    // It was asked before, and the answer got lost.
    if let Some(s) = state(&dir).filter(|s| s.done) {
        return Ok(s.placed);
    }
    let c = Config::load(env).map_err(|e| format!("{e}."))?;
    // One that was broken off in the middle is no beginning.
    undo(home, &dir);
    let (file, index) = open(&dir)?;
    let mut l = Laying {
        home,
        state: State {
            ids: index.sessions.iter().map(|s| s.id.clone()).collect(),
            talks: kept_in(env).join(format!(".cheaphand-{id}")),
            ..State::default()
        },
        user_home: c.user_home.display().to_string(),
        dir,
        file,
        index,
        notes: Vec::new(),
    };
    match l.lay(&c, env, room) {
        Ok(()) => {
            let _ = fs::remove_file(l.dir.join(PART));
            Ok(l.state.placed)
        }
        Err(why) => {
            undo(home, &l.dir);
            Err(why)
        }
    }
}

impl Laying<'_> {
    fn lay(&mut self, c: &Config, env: &Env, room: &Room) -> Result<(), String> {
        if room.roots.len() != self.index.roots.len() {
            return Err("The folders aren't those that were asked about".to_owned());
        }
        for id in &self.state.ids {
            if load_session(self.home, id).is_some() && load_about(self.home, id).went.is_none() {
                return Err("The session is here already".to_owned());
            }
        }
        save(&self.dir, &self.state)?;
        let mut paths = Vec::new();
        for (n, r) in room.roots.iter().enumerate() {
            let path = if r.how == How::Bare || self.index.roots[n].bare {
                if r.path.is_empty() || !Path::new(&r.path).is_dir() {
                    let new = make_space(self.home).map_err(io_at(self.home))?;
                    self.state.made.push(new.clone());
                    save(&self.dir, &self.state)?;
                    new
                } else {
                    PathBuf::from(&r.path)
                }
            } else {
                self.lay_root(n, r)?;
                PathBuf::from(&r.path)
            };
            paths.push(path);
        }
        let (from, to) = (
            &self.index.roots,
            paths.iter().map(|p| p.display().to_string()),
        );
        let pairs = from.iter().map(|r| r.path.clone()).zip(to).collect();
        let folder = real_home(self.home).display().to_string();
        let m = Moved::new(pairs, (self.index.folder.clone(), folder));
        let cwd = self.lay_sessions(c, env, &m, &paths)?;
        self.state.placed = Placed {
            cwd,
            notes: std::mem::take(&mut self.notes),
        };
        self.state.done = true;
        save(&self.dir, &self.state)
    }

    fn short(&self, p: &Path) -> String {
        tilde(&p.display().to_string(), &self.user_home)
    }

    /// Writes a part into a file of the move's.
    fn take(&mut self, part: &Part, to: &Path) -> Result<(), String> {
        let mut read = || -> io::Result<()> {
            self.file.seek(SeekFrom::Start(part.at))?;
            let mut out = File::create(to)?;
            let n = io::copy(&mut (&self.file).take(part.len), &mut out)?;
            if n == part.len {
                Ok(())
            } else {
                Err(io::ErrorKind::UnexpectedEof.into())
            }
        };
        read().map_err(io_at(to))
    }

    fn parts(&self, fits: impl Fn(&What) -> bool) -> Vec<Part> {
        let all = self.index.parts.iter().filter(|p| fits(&p.what));
        all.cloned().collect()
    }

    fn lay_root(&mut self, n: usize, r: &RoomRoot) -> Result<(), String> {
        let root = PathBuf::from(&r.path);
        if !root.is_absolute() {
            return Err(format!("{:?} is no folder", r.path));
        }
        let empty = |d: &Path| fs::read_dir(d).is_ok_and(|mut d| d.next().is_none());
        let is = fs::symlink_metadata(&root).is_ok();
        if r.how != How::There && is && !empty(&root) {
            return Err(format!("{} is there by now", self.short(&root)));
        }
        if !is {
            self.state.made.push(root.clone());
            save(&self.dir, &self.state)?;
            fs::create_dir_all(&root).map_err(io_at(&root))?;
        }
        let plots = self.index.roots[n].plots.clone();
        for (i, p) in plots.iter().enumerate() {
            let at = in_root(&root, &p.at);
            let known = r.plots.iter().find(|k| {
                !k.path.is_empty() && {
                    let k = Path::new(&k.path);
                    p.git.as_ref().is_some_and(|g| {
                        git::is_one(k) && git::is_same(k, &g.remotes, &[]) && git::is_full(k)
                    })
                }
            });
            let known = known.map(|k| k.path.clone());
            // The one that it would have been, or has no remotes to go by.
            let known = known.or_else(|| {
                let own = r.plots.get(i).filter(|k| !k.path.is_empty());
                own.map(|k| k.path.clone())
            });
            let of = p.of.map(|o| in_root(&root, &plots[o].at));
            self.lay_plot(n, i, p, &at, of.as_deref(), &known.unwrap_or_default())?;
        }
        Ok(())
    }

    /// Lays out one folder with its files, and the repository that it is.
    fn lay_plot(
        &mut self,
        n: usize,
        i: usize,
        p: &Laid,
        at: &Path,
        of: Option<&Path>,
        known: &str,
    ) -> Result<(), String> {
        let was_git = git::is_one(at);
        if fs::symlink_metadata(at).is_err() {
            self.state.made.push(at.to_owned());
            save(&self.dir, &self.state)?;
            fs::create_dir_all(at).map_err(io_at(at))?;
        }
        let fresh = fs::read_dir(at).is_ok_and(|mut d| d.next().is_none());
        // How it is before anything is done to it.
        let mut tracked = Default::default();
        let left = self.is_as_left(at);
        if !fresh {
            if was_git != p.git.is_some() {
                return Err(format!("{} is something else by now", self.short(at)));
            }
            if was_git {
                if !left && (git::is_in(at).is_some() || git::is_changed(at)) {
                    return Err(format!("{} has changes of its own by now", self.short(at)));
                }
                tracked = git::tracked(at);
            } else if !left && !p.at.is_empty() {
                return Err(format!("{} has files of its own by now", self.short(at)));
            }
            let shadow = Shadow::open(self.home, at).map_err(|e| format!("{e}."))?;
            let now = shadow.take().map_err(|e| format!("{e}."))?;
            let mut c = Changed {
                path: at.to_owned(),
                tree: now.tree,
                ..Changed::default()
            };
            if let Some(g) = &p.git {
                c.git = Some(git::before(at, g));
                let index = self.dir.join(format!("index-{n}-{i}"));
                git::copy_index(at, &index)?;
                c.index = index.exists().then_some(index);
            }
            self.state.changed.push(c);
            save(&self.dir, &self.state)?;
        }

        let incoming = self.dir.join("incoming");
        if let Some(g) = &p.git {
            if fresh {
                match of {
                    Some(of) => {
                        fs::remove_dir(at).map_err(io_at(at))?;
                        // Its commits have to be there first.
                        self.unpack(n, i, of, &incoming)?;
                        git::make_beside(of, at, g)?;
                    }
                    None => {
                        git::make(at, g, known)?;
                        self.unpack(n, i, at, &incoming)?;
                    }
                }
            } else {
                self.unpack(n, i, at, &incoming)?;
                if !left && !g.branch.is_empty() {
                    git::comes_after(at, &g.branch, &g.head)?;
                }
            }
            let _ = fs::remove_file(&incoming);
            for part in self.parts(|w| *w == What::GitIndex { root: n, plot: i }) {
                self.take(&part, &incoming)?;
            }
            git::become_like(at, g, &incoming, fresh && of.is_none())?;
            let _ = fs::remove_file(&incoming);
        }

        // The files, by way of cheaphand's own copies.
        let say = |e| format!("{e}.");
        let shadow = Shadow::open(self.home, at).map_err(say)?;
        for part in self.parts(|w| {
            *w == What::Copies {
                root: n,
                at: p.at.clone(),
            }
        }) {
            self.take(&part, &incoming)?;
            shadow.unpack(&incoming).map_err(say)?;
            let _ = fs::remove_file(&incoming);
        }
        let now = shadow.take().map_err(say)?;
        let mut stays = Vec::new();
        let mut paths = Vec::new();
        for c in shadow.changes(&now.tree, &p.tree).map_err(say)? {
            // Keys didn't go along, so that none came says nothing of them.
            let key = c.kind == "deleted"
                && !tracked.contains(&c.path)
                && crate::shell::is_kept(&c.path, &at.join(&c.path));
            if key { &mut stays } else { &mut paths }.push(c.path);
        }
        // One of these may come as a small one.
        let goes = |f: &&String| tracked.contains(*f) && !p.large.contains(f);
        let goes = now.skipped.iter().filter(goes).map(|f| at.join(f));
        self.put_aside(at, goes.collect())?;
        let done = shadow.restore(&p.tree, &now.tree, &paths).map_err(say)?;
        for f in &done.failed {
            // What Git ignores here for its user isn't seen.
            if !shadow.is_at(&p.tree, f) {
                return Err(format!(
                    "{} can't be written as it is on {}. A disk that takes two names for one, or not every name, can't hold it",
                    self.short(&at.join(f)),
                    self.index.host
                ));
            }
        }
        self.lay_files(n, i, at)?;
        if let Some(g) = &p.git {
            for m in git::modules(at) {
                // One that isn't there counts as deleted, and an empty one as not fetched.
                let _ = fs::create_dir_all(at.join(m));
            }
            git::refresh(at);
            git::is_whole(at, g, &[])?;
        }
        let stood = shadow.take().map_err(say)?;
        self.state.stood.push((at.to_owned(), stood.tree));
        save(&self.dir, &self.state)
    }

    fn unpack(&mut self, n: usize, i: usize, to: &Path, by: &Path) -> Result<(), String> {
        for part in self.parts(|w| *w == What::Objects { root: n, plot: i }) {
            self.take(&part, by)?;
            git::unpack(to, by)?;
        }
        Ok(())
    }

    /// Whether the sessions left this folder as it is now, when they went from here.
    fn is_as_left(&self, at: &Path) -> bool {
        super::look::is_as_left(self.home, &self.state.ids, at)
    }

    /// Takes these away from a folder that was here, and writes down first what is to come in their
    /// place or anew.
    fn put_aside(&mut self, at: &Path, paths: Vec<PathBuf>) -> Result<(), String> {
        let mut no: usize = self.state.changed.iter().map(|c| c.came.len()).sum();
        let Some(c) = self.state.changed.iter_mut().find(|c| c.path == at) else {
            return Ok(());
        };
        let from = c.came.len();
        let mut made = BTreeSet::new();
        for to in paths {
            let was = match fs::symlink_metadata(&to) {
                Ok(m) if m.is_dir() => continue,
                Ok(_) => {
                    no += 1;
                    Some(self.dir.join(format!("was-{no}")))
                }
                Err(_) => {
                    let above = to.ancestors().skip(1).take_while(|d| *d != at);
                    let mut new: Vec<_> = above.filter(|d| !d.exists()).collect();
                    new.reverse();
                    for d in new {
                        if made.insert(d.to_owned()) {
                            c.came.push((d.to_owned(), None));
                        }
                    }
                    None
                }
            };
            c.came.push((to, was));
        }
        let came = c.came[from..].to_vec();
        if came.is_empty() {
            return Ok(());
        }
        save(&self.dir, &self.state)?;
        for (to, was) in came {
            if let Some(was) = was {
                move_file(&to, &was).map_err(io_at(&to))?;
            }
        }
        Ok(())
    }

    /// Files that came as they are.
    fn lay_files(&mut self, n: usize, i: usize, at: &Path) -> Result<(), String> {
        let of = |w: &What| matches!(w, What::File { root, plot, .. } | What::Link { root, plot, .. } | What::Blob { root, plot, .. } if (*root, *plot) == (n, i));
        let parts = self.parts(of);
        let comes = |p: &Part| {
            let (path, large) = match &p.what {
                What::File { path, large, .. } => (path, *large),
                What::Blob { path, .. } => (path, true),
                What::Link { path, .. } => (path, false),
                _ => return None,
            };
            let to = at.join(path);
            let stays = behind_link(at, path) || (!large && fs::symlink_metadata(&to).is_ok());
            (!stays).then_some(to)
        };
        self.put_aside(at, parts.iter().filter_map(comes).collect())?;
        for part in parts {
            let (path, large) = match &part.what {
                What::File { path, large, .. } => (path, *large),
                What::Blob { path, .. } => (path, true),
                What::Link { path, .. } => (path, false),
                _ => continue,
            };
            let to = at.join(path);
            if behind_link(at, path) {
                return Err(format!(
                    "A folder on the way to {} is a link here",
                    self.short(&to)
                ));
            }
            if !large && fs::symlink_metadata(&to).is_ok() {
                self.notes.push(format!(
                    "{} was there already, and stays as it was.",
                    self.short(&to)
                ));
                continue;
            }
            if let Some(d) = to.parent() {
                fs::create_dir_all(d).map_err(io_at(d))?;
            }
            let new = self.dir.join("file");
            let mut mode = 0;
            match &part.what {
                What::Link { .. } => {
                    self.take(&part, &new)?;
                    let target = fs::read_to_string(&new).map_err(io_at(&new))?;
                    std::os::unix::fs::symlink(target, &to).map_err(io_at(&to))?;
                    continue;
                }
                What::Blob { id, mode: m, .. } => {
                    mode = *m;
                    git::write_blob(at, id, &new)?;
                }
                What::File { mode: m, .. } => {
                    mode = *m;
                    self.take(&part, &new)?;
                }
                _ => {}
            }
            put_file(&new, &to, mode).map_err(io_at(&to))?;
        }
        Ok(())
    }

    fn lay_sessions(
        &mut self,
        c: &Config,
        env: &Env,
        m: &Moved,
        paths: &[PathBuf],
    ) -> Result<String, String> {
        let kit = Kit::gather(c, env, &c.user_home);
        let mut main = String::new();
        for s in self.index.sessions.clone() {
            let (records, talk) = (self.records().join(&s.id), self.state.talks.join(&s.id));
            // One that nothing was said in yet has no conversation.
            let said = |w: &What| matches!(w, What::Talk { session, .. } if *session == s.id);
            let talk = { self.index.parts.iter() }
                .any(|p| said(&p.what))
                .then_some(&talk);
            for d in std::iter::once(&records).chain(talk) {
                let mut make = DirBuilder::new();
                make.recursive(true).mode(0o700);
                make.create(d).map_err(io_at(d))?;
            }
            for part in self.parts(|w| matches!(w, What::Record { session, .. } | What::Talk { session, .. } if *session == s.id)) {
                self.lay_record(&part, m)?;
            }
            let within = in_root(&paths[s.root], &s.within);
            let cwd = if within.is_dir() {
                within
            } else {
                paths[s.root].clone()
            };
            let bare = self.index.roots[s.root].bare;
            let info = self.record(&records, c, &kit, m, &cwd, bare)?;
            if s.id == self.index.session {
                main = info.cwd.display().to_string();
            }
        }
        for part in self.parts(|w| matches!(w, What::Received { .. })) {
            if let What::Received { name } = &part.what {
                let to = self.home.join("received").join(name);
                if !to.exists() {
                    let dir = to.parent().unwrap_or(self.home).to_owned();
                    let mut make = DirBuilder::new();
                    make.recursive(true).mode(0o700);
                    make.create(&dir).map_err(io_at(&dir))?;
                    self.take(&part, &to)?;
                }
            }
        }
        Ok(main)
    }

    fn records(&self) -> PathBuf {
        self.dir.join("records")
    }

    fn lay_record(&mut self, part: &Part, m: &Moved) -> Result<(), String> {
        let (to, path) = match &part.what {
            What::Record { session, path } => (self.records().join(session).join(path), path),
            What::Talk { session, path } => (self.state.talks.join(session).join(path), path),
            _ => return Ok(()),
        };
        if let Some(d) = to.parent() {
            fs::create_dir_all(d).map_err(io_at(d))?;
        }
        self.file
            .seek(SeekFrom::Start(part.at))
            .map_err(io_at(&to))?;
        let mut from = (&self.file).take(part.len);
        if matches!(&part.what, What::Talk { .. }) {
            return match path.as_str() {
                "events.jsonl" => copy_talk(from, &to, m),
                "workspace.yaml" => {
                    let mut text = String::new();
                    from.read_to_string(&mut text)
                        .and_then(|_| put(&to, workspace(&text, m).as_bytes()))
                }
                _ => File::create(&to).and_then(|mut f| io::copy(&mut from, &mut f).map(drop)),
            }
            .map_err(io_at(&to));
        }
        let mut text = Vec::new();
        from.read_to_end(&mut text).map_err(io_at(&to))?;
        let text = match path.as_str() {
            "notes.json" => notes(&text, m).unwrap_or(text),
            _ => m.kept(&text),
        };
        put(&to, &text).map_err(io_at(&to))
    }

    /// Has the record of a session say what holds for it here.
    fn record(
        &self,
        dir: &Path,
        c: &Config,
        kit: &Kit,
        m: &Moved,
        cwd: &Path,
        bare: bool,
    ) -> Result<SessionInfo, String> {
        let at = dir.join("session.json");
        let text = fs::read(&at).map_err(io_at(&at))?;
        let mut s: SessionInfo = serde_json::from_slice(&text)
            .map_err(|e| format!("The record of the session can't be read: {e}"))?;
        let was = s.cwd.display().to_string();
        cwd.clone_into(&mut s.cwd);
        if !s.about.as_os_str().is_empty() {
            s.about = m.path(&s.about.display().to_string()).into();
        }
        // What ran there without a question was said of that machine.
        s.rules.retain(|r| r.verdict != Verdict::Allow);
        if s.permissions == Some(Permissions::All) {
            s.permissions = None;
        }
        if !s.profile.is_empty() && kit.profiles.get(&s.profile).is_err() {
            s.profile.clear();
        }
        let needs = Needs {
            own_provider: self.index.own_provider,
            models: vec![s.model.clone()],
            ..Needs::default()
        };
        if !s.model.is_empty() && !models_gone(c, &needs).is_empty() {
            (s.model, s.effort) = (String::new(), String::new());
        }
        s.came = self.came(&was, cwd, bare);
        let text = serde_json::to_string(&s).map_err(|e| e.to_string())?;
        write_whole(&at, &text).map_err(io_at(&at))?;
        let at = dir.join("about.json");
        if let Ok(text) = fs::read(&at) {
            let mut a: cheaphand_protocol::About =
                serde_json::from_slice(&text).unwrap_or_default();
            a.went = None;
            for x in &mut a.attachments {
                x.target = m.path(&x.target);
            }
            let text = serde_json::to_string(&a).map_err(|e| e.to_string())?;
            write_whole(&at, &text).map_err(io_at(&at))?;
        }
        Ok(s)
    }

    /// What the agent hears with the next message, since all it knows is of the other machine.
    fn came(&self, was: &str, cwd: &Path, bare: bool) -> String {
        let i = &self.index;
        let (host, system) = this();
        let cwd = cwd.display();
        let mut out = format!(
            "This session has moved from the machine {} ({}) to {host} ({system}). What was {was} there is {cwd} here, and paths before this are of the old machine. What ran there doesn't run here.",
            i.host, i.system
        );
        if bare {
            out = format!(
                "This session has moved from the machine {} ({}) to {host} ({system}), without its files. It worked in {was} there and is in {cwd} here. What ran there doesn't run here.",
                i.host, i.system
            );
        }
        if !i.left.is_empty() && !bare {
            let few: Vec<&str> = i.left.iter().take(5).map(String::as_str).collect();
            let more = if i.left.len() > 5 { " and more" } else { "" };
            out.push_str(&format!(
                " The user left these there: {}{more}.",
                few.join(", ")
            ));
        }
        out
    }
}

/// Whether a folder on the way to `path` in `root` is a link.
fn behind_link(root: &Path, path: &str) -> bool {
    let mut at = root.to_owned();
    let dirs = Path::new(path)
        .parent()
        .into_iter()
        .flat_map(Path::components);
    dirs.into_iter().any(|d| {
        at.push(d);
        fs::symlink_metadata(&at).is_ok_and(|m| m.is_symlink())
    })
}

/// Puts a file where it belongs, at once and with who may read it.
fn put_file(from: &Path, to: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    // It may be on another disk.
    let name = to
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let new = to.with_file_name(format!(".{name}.cheaphand"));
    let mut open = File::options();
    open.write(true).create(true).truncate(true).mode(0o600);
    let mut out = open.open(&new)?;
    io::copy(&mut File::open(from)?, &mut out)?;
    fs::set_permissions(&new, fs::Permissions::from_mode(mode & 0o777))?;
    fs::rename(&new, to)?;
    fs::remove_file(from)
}

/// Moves a file, also to another disk.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::rename(from, to).or_else(|_| {
        let mode = fs::metadata(from)?.permissions().mode();
        put_file(from, to, mode)
    })
}

/// Shows the sessions of a move that is laid out, once the other machine has let go of them. Says
/// which these are.
///
/// # Errors
/// If they can't be put in their place; asking again goes on with it.
pub fn settle(home: &Path, env: &Env, id: &str) -> Result<Vec<String>, String> {
    let dir = dir_of(home, id)?;
    let _held = hold();
    let Some(s) = state(&dir).filter(|s| s.done) else {
        return Err("There is nothing here that waits to be taken up".to_owned());
    };
    let old = dir.join("old");
    fs::create_dir_all(&old).map_err(io_at(&old))?;
    let own = session_dir(home, "x");
    let all = own.parent().unwrap_or(home);
    let talks = kept_in(env);
    for d in [all, &talks] {
        fs::create_dir_all(d).map_err(io_at(d))?;
    }
    for id in &s.ids {
        // The conversation comes first, since the record is what shows it.
        let new = s.talks.join(id);
        if new.exists() {
            let to = talks.join(id);
            if to.exists() {
                // It may be on another disk than the rest.
                fs::rename(&to, s.talks.join(format!("old-{id}"))).map_err(io_at(&to))?;
            }
            fs::rename(&new, &to).map_err(io_at(&to))?;
        }
        let new = dir.join("records").join(id);
        if new.exists() {
            let to = session_dir(home, id);
            if to.exists() {
                fs::rename(&to, old.join(id)).map_err(io_at(&to))?;
            }
            fs::rename(&new, &to).map_err(io_at(&to))?;
        }
    }
    let _ = fs::remove_dir_all(&s.talks);
    let _ = fs::remove_dir_all(&dir);
    Ok(s.ids)
}

/// Puts back what was changed here for a move that came to nothing.
pub(super) fn undo(home: &Path, dir: &Path) {
    let Some(s) = state(dir) else { return };
    if s.talks
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(".cheaphand-"))
    {
        let _ = fs::remove_dir_all(&s.talks);
    }
    let _ = fs::remove_dir_all(dir.join("records"));
    let is_new = |at: &Path| {
        // Somebody has worked in it since.
        let was = s.stood.iter().find(|x| x.0 == at).map(|x| &x.1);
        was.is_some_and(|was| {
            let now = Shadow::open(home, at).and_then(|x| x.take());
            now.is_ok_and(|n| n.tree != *was)
        })
    };
    for c in s.changed.iter().rev() {
        if s.made.iter().any(|m| c.path.starts_with(m)) || is_new(&c.path) {
            continue;
        }
        for (at, was) in c.came.iter().rev() {
            match was {
                Some(was) if was.exists() => drop(move_file(was, at)),
                // It was never taken away.
                Some(_) => {}
                // A folder goes if nothing else is in it.
                None => drop(fs::remove_file(at).or_else(|_| fs::remove_dir(at))),
            }
        }
        if let Some(b) = &c.git {
            let _ = git::go_back(&c.path, b, c.index.as_deref());
        }
        if let Ok(x) = Shadow::open(home, &c.path)
            && let Ok(now) = x.take()
            && let Ok(all) = x.changes(&now.tree, &c.tree)
        {
            let all: Vec<_> = all.into_iter().map(|c| c.path).collect();
            let _ = x.restore(&c.tree, &now.tree, &all);
        }
    }
    let new: Vec<&PathBuf> = s.stood.iter().map(|x| &x.0).filter(|p| is_new(p)).collect();
    for m in s.made.iter().rev() {
        if !new.iter().any(|n| n.starts_with(m)) {
            let _ = fs::remove_dir_all(m);
        }
    }
    let _ = fs::remove_file(dir.join(STATE));
}

/// Writes down with each session how its folders are as it goes, so that it is known when it comes
/// back whether anything has changed. Says which sessions go.
///
/// # Errors
/// If what was packed is gone.
pub fn left_at(home: &Path, id: &str) -> Result<Vec<String>, String> {
    let (index, ids) = made_of(home, id)?;
    // From here on it is on its way, whatever changes.
    let gone = dir_of(home, id)?.join(GONE);
    write_whole(&gone, "").map_err(io_at(&gone))?;
    let of = |r: &super::Root| {
        let root = PathBuf::from(&r.path);
        let one = move |p: &Laid| LeftPlot {
            path: in_root(&root, &p.at).display().to_string(),
            tree: p.whole.clone(),
            head: p.git.as_ref().map(|g| g.head.clone()).unwrap_or_default(),
            branch: p.git.as_ref().map(|g| g.branch.clone()).unwrap_or_default(),
        };
        r.plots.iter().map(one).collect::<Vec<_>>()
    };
    let left = Left {
        plots: index.roots.iter().flat_map(of).collect(),
    };
    let text = serde_json::to_string(&left).map_err(|e| e.to_string())?;
    for id in &ids {
        let at = session_dir(home, id).join(LEFT);
        write_whole(&at, &text).map_err(io_at(&at))?;
    }
    Ok(ids)
}
