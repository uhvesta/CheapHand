//! Puts all that goes along into one file, and says later whether it is still as it was then.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use cheaphand_protocol::{Known, Parcel, Room, Take};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::look::{all_of, plots_of, real_home, root_of, secrets};
use super::{
    FORMAT, Index, Laid, Packed, Part, Root, STAYS, What, age, dir_of, git, in_root, io_at, moves,
    this,
};
use crate::config::{Config, Env, write_whole};
use crate::elsewhere::kept_in;
use crate::snapshot::{Shadow, Snap};
use crate::spaces::{is_made, space_of};
use crate::store::{SessionInfo, room_in, session_dir};
use crate::turns::Turns;

/// The names in the folder of a move: what was made here, and the parcel.
const MADE: &str = "made.json";
const PARCEL: &str = "parcel";
/// Says that the sessions in the parcel are let go of.
pub(super) const GONE: &str = "gone";
/// What a session left behind here at an earlier move.
pub(super) const LEFT: &str = "left.json";
/// Files of the runtime's that belong to whoever has the session open, or that count once.
const NOT_TALK: [&str; 3] = [".lock", ".hold", "-survival-pending.json"];

/// What a parcel was made of, to tell whether another one would be the same.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Made {
    take: Take,
    ids: Vec<String>,
    known: Vec<Vec<Known>>,
    parcel: Parcel,
    index: Index,
    /// The files of the sessions, with their length and when they were written.
    files: Vec<(PathBuf, u64, i64, i64)>,
    /// What was staged in each checkout, in short.
    staged: BTreeMap<String, String>,
}

struct Writer {
    out: BufWriter<File>,
    sum: Sha256,
    at: u64,
    parts: Vec<Part>,
}

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.out.write_all(buf)?;
        self.sum.update(buf);
        self.at += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

impl Writer {
    fn part(
        &mut self,
        what: What,
        from: &Path,
        put: impl FnOnce(&mut Self) -> io::Result<()>,
    ) -> Result<(), String> {
        let at = self.at;
        put(self).map_err(io_at(from))?;
        let len = self.at - at;
        self.parts.push(Part { what, at, len });
        Ok(())
    }

    fn file(&mut self, what: What, from: &Path) -> Result<(), String> {
        let mut f = File::open(from).map_err(io_at(from))?;
        self.part(what, from, |w| io::copy(&mut f, w).map(drop))
    }

    fn text(&mut self, what: What, text: &[u8]) -> Result<(), String> {
        self.part(what, Path::new("the parcel"), |w| w.write_all(text))
    }
}

/// The files below a folder that can be copied, by their paths in it. Links could lead anywhere.
fn below(dir: &Path, at: &str, out: &mut Vec<String>) {
    for e in fs::read_dir(dir.join(at)).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = if at.is_empty() {
            name
        } else {
            format!("{at}/{name}")
        };
        match e.file_type() {
            Ok(t) if t.is_dir() => below(dir, &path, out),
            Ok(t) if t.is_file() => out.push(path),
            _ => {}
        }
    }
}

fn mark(at: &Path) -> Option<(PathBuf, u64, i64, i64)> {
    let m = fs::metadata(at).ok()?;
    Some((at.to_owned(), m.len(), m.mtime(), m.mtime_nsec()))
}

/// The files of a session: its record here, and what the runtime has of it.
fn files_of(home: &Path, env: &Env, id: &str) -> Vec<(What, PathBuf)> {
    let mut out = Vec::new();
    let (dir, mut all) = (session_dir(home, id), Vec::new());
    below(&dir, "", &mut all);
    all.sort();
    for path in all.into_iter().filter(|p| p != LEFT) {
        let from = dir.join(&path);
        let session = id.to_owned();
        out.push((What::Record { session, path }, from));
    }
    let (dir, mut all) = (kept_in(env).join(id), Vec::new());
    below(&dir, "", &mut all);
    all.sort();
    for path in all {
        if NOT_TALK.iter().any(|n| path.ends_with(n)) {
            continue;
        }
        let from = dir.join(&path);
        let session = id.to_owned();
        out.push((What::Talk { session, path }, from));
    }
    out
}

fn staged(dir: &Path) -> String {
    let all = git::git(dir, &["ls-files", "--stage", "-v"]).unwrap_or_default();
    hex(&Sha256::digest(all))
}

pub(super) fn hex(sum: &[u8]) -> String {
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

/// The folder that the copies of a session's files are of.
pub(super) fn copied_at(cwd: &Path) -> PathBuf {
    let top = cwd.ancestors().find(|d| d.join(".git").exists());
    top.unwrap_or(cwd).to_owned()
}

/// Where `path` is in `root`, empty for that itself.
fn within(root: &Path, path: &Path) -> String {
    let rest = path.strip_prefix(root).unwrap_or(Path::new(""));
    rest.display().to_string()
}

/// A folder whose copies go along, with those of the sessions there.
struct Copied {
    root: usize,
    at: String,
    shadow: Shadow,
    trees: Vec<String>,
    /// Names that stay, in all of them.
    hidden: Vec<String>,
}

impl Copied {
    /// Finds the names that stay among those that only earlier copies have.
    fn hide(&mut self, dir: &Path, chosen: &[String]) -> Result<(), String> {
        let say = |e| format!("{e}.");
        let mut last: Option<&String> = None;
        let mut found = Vec::new();
        for t in &self.trees {
            match last {
                None => found.extend(secrets(dir, &self.shadow, t).map_err(say)?),
                Some(l) => {
                    let new = self.shadow.changes(l, t).map_err(say)?;
                    let new = new.into_iter().filter(|c| c.kind != "deleted");
                    let new = new.map(|c| c.path);
                    found.extend(new.filter(|p| crate::shell::is_kept(p, &dir.join(p))));
                }
            }
            last = Some(t);
        }
        let known = git::tracked(dir);
        found.retain(|f| !known.contains(f));
        found.retain(|f| !chosen.contains(&dir.join(f).display().to_string()));
        self.hidden.extend(found);
        self.hidden.sort();
        self.hidden.dedup();
        Ok(())
    }

    fn bared(&self, tree: &str) -> Result<String, String> {
        if self.hidden.is_empty() {
            return Ok(tree.to_owned());
        }
        let new = self.shadow.without(tree, &self.hidden);
        new.map_err(|e| format!("{e}."))
    }

    /// Writes them into the file `to`. Those of which something is gone can't be had any more.
    fn write(&self, trees: &[String], known: &[&str], to: &Path) -> Result<(), String> {
        let mut own: Vec<&str> = trees.iter().map(String::as_str).collect();
        own.sort_unstable();
        own.dedup();
        let all = self.shadow.pack(&own, known, to);
        if all.is_ok() || own.len() < 2 {
            return all.map_err(|e| format!("{e}."));
        }
        own.retain(|t| self.shadow.pack(&[t], known, to).is_ok());
        let all = self.shadow.pack(&own, known, to);
        all.map_err(|e| format!("{e}."))
    }
}

/// Makes the parcel for the sessions `ids`, the first of which was asked for. `room` is what the
/// other machine said. One that was made before is as good, if nothing has changed since.
///
/// # Errors
/// Says to the user why it can't be made.
pub fn pack(
    home: &Path,
    env: &Env,
    ids: &[String],
    take: &Take,
    room: &Room,
) -> Result<Parcel, String> {
    let known: Vec<Vec<Known>> = room.roots.iter().map(|r| r.plots.clone()).collect();
    for e in fs::read_dir(moves(home)).into_iter().flatten().flatten() {
        let Some(m) = made(&e.path()) else { continue };
        let changed = e.metadata().and_then(|m| m.modified());
        let new = changed.is_ok_and(|t| age(t) < STAYS) && !e.path().join(GONE).exists();
        if new && m.take == *take && m.ids == ids && m.known == known && still(home, &m).is_ok() {
            return Ok(m.parcel);
        }
        if m.take.session == take.session {
            let _ = fs::remove_dir_all(e.path());
        }
    }
    let id = Uuid::new_v4().to_string();
    let dir = dir_of(home, &id)?;
    let mut make = DirBuilder::new();
    make.recursive(true).mode(0o700);
    make.create(&dir).map_err(io_at(&dir))?;
    let r = write(home, env, ids, take, room, &dir, &id).and_then(|m| {
        let text = serde_json::to_string(&m).map_err(|e| e.to_string())?;
        write_whole(&dir.join(MADE), &text).map_err(io_at(&dir))?;
        Ok(m.parcel)
    });
    if r.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    r
}

fn made(dir: &Path) -> Option<Made> {
    serde_json::from_slice(&fs::read(dir.join(MADE)).ok()?).ok()
}

#[expect(clippy::too_many_lines, reason = "one piece after the other")]
fn write(
    home: &Path,
    env: &Env,
    ids: &[String],
    take: &Take,
    room: &Room,
    dir: &Path,
    id: &str,
) -> Result<Made, String> {
    let c = Config::load(env).map_err(|e| format!("{e}."))?;
    let all = all_of(home, ids);
    let at = dir.join(PARCEL);
    let mut open = File::options();
    let out = open.write(true).create_new(true).mode(0o600).open(&at);
    let mut w = Writer {
        out: BufWriter::with_capacity(1 << 20, out.map_err(io_at(&at))?),
        sum: Sha256::new(),
        at: 0,
        parts: Vec::new(),
    };
    let folder = real_home(home);
    let (host, system) = this();
    let mut index = Index {
        format: FORMAT,
        session: take.session.clone(),
        host,
        system,
        home: c.user_home.display().to_string(),
        folder: folder.display().to_string(),
        own_provider: !c.provider.is_null(),
        ..Index::default()
    };
    let mut m = Made {
        take: take.clone(),
        ids: ids.to_vec(),
        known: room.roots.iter().map(|r| r.plots.clone()).collect(),
        ..Made::default()
    };

    // The folders, in the order that the other machine was told of them.
    let mut roots: Vec<PathBuf> = Vec::new();
    for (s, _) in &all {
        let r = root_of(home, &s.cwd);
        if !roots.contains(&r) {
            roots.push(r);
        }
    }
    let mut copied: Vec<Copied> = Vec::new();
    for (n, root) in roots.iter().enumerate() {
        let to = room.roots.get(n);
        let bare = to.is_none_or(|r| r.how == cheaphand_protocol::How::Bare);
        let mut r = Root {
            path: root.display().to_string(),
            space: space_of(home, root).is_some(),
            bare,
            plots: Vec::new(),
        };
        if !bare {
            let known = to.map(|r| r.plots.as_slice()).unwrap_or_default();
            let left = &mut index.left;
            lay_root(
                home,
                root,
                n,
                known,
                take,
                &mut r,
                &mut copied,
                &mut w,
                left,
                dir,
            )?;
            for p in &r.plots {
                if p.git.is_some() {
                    m.staged
                        .insert(p.at.clone() + "\n" + &r.path, staged(&in_root(root, &p.at)));
                }
            }
        }
        index.roots.push(r);
    }

    // The copies of files that rewinds need.
    let mut turns: Vec<Option<Turns>> = Vec::new();
    for (s, _) in &all {
        let root = root_of(home, &s.cwd);
        let n = roots.iter().position(|r| *r == root).unwrap_or(0);
        let (t, _) = Turns::load(home, &s.id);
        let trees = t.trees();
        index.sessions.push(Packed {
            id: s.id.clone(),
            root: n,
            within: within(&root, &s.cwd),
        });
        if index.roots[n].bare || trees.is_empty() {
            turns.push(None);
            continue;
        }
        let of = copied_at(&s.cwd);
        let at = within(&root, &of);
        let known = copied.iter().position(|c| c.root == n && c.at == at);
        let known = match known {
            Some(k) => k,
            None => {
                let Ok(shadow) = Shadow::open(home, &of) else {
                    turns.push(None);
                    continue;
                };
                copied.push(Copied {
                    root: n,
                    at,
                    shadow,
                    trees: Vec::new(),
                    hidden: Vec::new(),
                });
                copied.len() - 1
            }
        };
        let has = trees.into_iter().filter(|t| copied[known].shadow.has(t));
        let has: Vec<_> = has.collect();
        copied[known].trees.extend(has);
        turns.push(Some(t));
    }
    let mut new_names: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    for c in &mut copied {
        let root = &roots[c.root];
        let of = in_root(root, &c.at);
        c.hide(&of, &take.files)?;
        let mut trees = Vec::new();
        for t in &c.trees {
            let bare = c.bared(t)?;
            new_names.insert(t.clone(), (bare.clone(), c.hidden.clone()));
            trees.push(bare);
        }
        let plot = index.roots[c.root].plots.iter_mut().find(|p| p.at == c.at);
        let mut head = String::new();
        if let Some(p) = plot {
            p.tree = c.bared(&p.whole)?;
            trees.push(p.tree.clone());
            if let Some(g) = p.git.as_ref().filter(|g| !g.head.is_empty()) {
                let tree = format!("{}^{{tree}}", g.head);
                head = git::git(&of, &["rev-parse", "--verify", "-q", &tree])?;
            }
            let own = c.hidden.iter().filter(|h| of.join(h).exists());
            index
                .left
                .extend(own.map(|h| of.join(h).display().to_string()));
        }
        let known: Vec<&str> = Some(head.as_str())
            .filter(|h| !h.is_empty())
            .into_iter()
            .collect();
        let file = dir.join("copies");
        c.write(&trees, &known, &file)?;
        let what = What::Copies {
            root: c.root,
            at: c.at.clone(),
        };
        w.file(what, &file)?;
        let _ = fs::remove_file(&file);
    }

    let mut received = Vec::new();
    for ((s, _), t) in all.iter().zip(turns) {
        for (what, from) in files_of(home, env, &s.id) {
            m.files.extend(mark(&from));
            let is = |name: &str| matches!(&what, What::Record { path, .. } if path == name);
            if is("turns.json")
                && let Some(t) = &t
            {
                let t = t.renamed(&new_names);
                let text = serde_json::to_vec(&t).map_err(|e| e.to_string())?;
                w.text(what, &text)?;
                continue;
            }
            if matches!(&what, What::Talk { path, .. } if path == "events.jsonl") {
                names_received(&from, &folder, &mut received).map_err(io_at(&from))?;
            }
            w.file(what, &from)?;
        }
        add_named(s, &folder, &mut received);
    }
    received.sort();
    received.dedup();
    for name in received {
        let from = home.join("received").join(&name);
        // It stays for a while only.
        if from.is_file() {
            w.file(What::Received { name }, &from)?;
        }
    }

    index.parts = std::mem::take(&mut w.parts);
    let start = w.at;
    let text = serde_json::to_vec(&index).map_err(|e| e.to_string())?;
    let end = |w: &mut Writer| {
        w.write_all(&text)?;
        // Where that begins is what whoever reads it looks at first.
        w.write_all(&start.to_be_bytes())?;
        w.flush()
    };
    end(&mut w).map_err(io_at(&at))?;
    m.parcel = Parcel {
        session: take.session.clone(),
        id: id.to_owned(),
        bytes: w.at,
        sum: hex(&w.sum.finalize()),
    };
    m.index = index;
    room_in(dir).map_err(io_at(dir))?;
    Ok(m)
}

/// Pictures that a front end had sent, which the conversation names by where they are.
fn names_received(from: &Path, folder: &Path, out: &mut Vec<String>) -> io::Result<()> {
    let within = format!("{}/received/", folder.display());
    let mut read = BufReader::new(File::open(from)?);
    let mut line = Vec::new();
    while read.read_until(b'\n', &mut line)? > 0 {
        let text = String::from_utf8_lossy(&line);
        for rest in text.split(&within).skip(1) {
            let plain = |c: char| c.is_alphanumeric() || "-_.".contains(c);
            out.push(rest.chars().take_while(|c| plain(*c)).collect());
        }
        line.clear();
    }
    out.retain(|n| !n.is_empty() && !n.starts_with('.'));
    out.sort();
    out.dedup();
    Ok(())
}

fn add_named(s: &SessionInfo, folder: &Path, out: &mut Vec<String>) {
    let within = folder.join("received");
    for a in crate::load_about(folder, &s.id).attachments {
        if let Ok(name) = Path::new(&a.target).strip_prefix(&within) {
            out.push(name.display().to_string());
        }
    }
}

#[expect(clippy::too_many_arguments, reason = "all of it is of one parcel")]
fn lay_root(
    home: &Path,
    root: &Path,
    n: usize,
    known: &[Known],
    take: &Take,
    r: &mut Root,
    copied: &mut Vec<Copied>,
    w: &mut Writer,
    left: &mut Vec<String>,
    dir: &Path,
) -> Result<(), String> {
    let plots = plots_of(home, root).map_err(|e| format!("{e}."))?;
    let mut commons: Vec<(PathBuf, usize)> = Vec::new();
    // Where the repository itself is comes before its other checkouts.
    let mut order: Vec<usize> = (0..plots.len()).collect();
    order.sort_by_key(|i| root.join(&plots[*i].0).join(".git").is_file());
    let mut shadows: Vec<Option<(String, Shadow)>> = plots.into_iter().map(Some).collect();
    for i in order {
        let Some((at, shadow)) = shadows[i].take() else {
            continue;
        };
        let of = in_root(root, &at);
        let Snap { tree, skipped } = shadow.take().map_err(|e| format!("{e}."))?;
        let plot = r.plots.len();
        let mut laid = Laid {
            at: at.clone(),
            whole: tree.clone(),
            ..Laid::default()
        };
        if git::is_one(&of) {
            let common = git::common_dir(&of);
            let first = commons.iter().find(|c| c.0 == common).map(|c| c.1);
            let whole = r.space && of.join(".git").is_dir();
            let s = git::stands(&of, whole)?;
            let mut has = known.get(i).map(|k| k.tips.clone()).unwrap_or_default();
            if let Some(g) = first.and_then(|f| r.plots[f].git.as_ref()) {
                has.extend(g.refs.values().cloned());
            }
            let file = dir.join("objects");
            git::pack(&of, &s, &has, &file)?;
            w.file(What::Objects { root: n, plot }, &file)?;
            let _ = fs::remove_file(&file);
            git::copy_index(&of, &file)?;
            if file.exists() {
                w.file(What::GitIndex { root: n, plot }, &file)?;
                let _ = fs::remove_file(&file);
            }
            if first.is_none() {
                commons.push((common, plot));
            }
            laid.of = first;
            laid.git = Some(s);
        }
        for path in skipped {
            let from = of.join(&path);
            let Ok(meta) = fs::symlink_metadata(&from) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let mode = meta.permissions().mode() & 0o777;
            laid.large.push(path.clone());
            // One that is as it is in a commit is there with that.
            if let Some(id) = laid.git.as_ref().and_then(|_| git::same_blob(&of, &path)) {
                let what = What::Blob {
                    root: n,
                    plot,
                    path,
                    mode,
                    id,
                };
                w.text(what, b"")?;
            } else {
                let what = What::File {
                    root: n,
                    plot,
                    path,
                    mode,
                    large: true,
                };
                w.file(what, &from)?;
            }
        }
        let ignored = if laid.git.is_some() {
            git::ignored(&of)
        } else {
            Vec::new()
        };
        for path in ignored {
            let from = of.join(&path);
            if take.files.contains(&from.display().to_string()) {
                lay_chosen(&of, path.trim_end_matches('/'), (n, plot), w)?;
            } else if !is_made(&path) {
                left.push(from.display().to_string());
            }
        }
        r.plots.push(laid);
        copied.push(Copied {
            root: n,
            at,
            shadow,
            trees: Vec::new(),
            hidden: Vec::new(),
        });
        let c = copied.last_mut();
        if let Some(c) = c {
            c.trees.push(tree);
        }
    }
    Ok(())
}

/// Adds a file, a link or all in a folder that Git ignores and that was picked.
fn lay_chosen(of: &Path, path: &str, to: (usize, usize), w: &mut Writer) -> Result<(), String> {
    let from = of.join(path);
    let (root, plot) = to;
    let m = fs::symlink_metadata(&from).map_err(io_at(&from))?;
    if m.is_dir() {
        let all = fs::read_dir(&from).map_err(io_at(&from))?;
        let mut names: Vec<_> = all.flatten().map(|e| e.file_name()).collect();
        names.sort();
        for n in names {
            // A name that isn't text can't be written down.
            if let Some(n) = n.to_str() {
                lay_chosen(of, &format!("{path}/{n}"), to, w)?;
            }
        }
        return Ok(());
    }
    let path = path.to_owned();
    if m.is_symlink() {
        let to = fs::read_link(&from).map_err(io_at(&from))?;
        let to = to.display().to_string();
        return w.text(What::Link { root, plot, path }, to.as_bytes());
    }
    if m.is_file() {
        let mode = m.permissions().mode() & 0o777;
        let what = What::File {
            root,
            plot,
            path,
            mode,
            large: false,
        };
        return w.file(what, &from);
    }
    Ok(())
}

/// Whether all is still as it is in the parcel.
///
/// # Errors
/// Says what has changed since.
pub fn is_same(home: &Path, id: &str) -> Result<(), String> {
    let dir = dir_of(home, id)?;
    let m = made(&dir).ok_or("What was packed is gone")?;
    if dir.join(GONE).exists() {
        return Ok(());
    }
    still(home, &m)
}

fn still(home: &Path, m: &Made) -> Result<(), String> {
    for f in &m.files {
        if mark(&f.0).as_ref() != Some(f) {
            return Err("Something was said in the session meanwhile".to_owned());
        }
    }
    for r in m.index.roots.iter().filter(|r| !r.bare) {
        let root = Path::new(&r.path);
        for p in &r.plots {
            let of = in_root(root, &p.at);
            let changed = || format!("{} has changed meanwhile", of.display());
            let now = Shadow::open(home, &of).and_then(|s| s.take());
            let now = now.map_err(|e| format!("{}: {e}", of.display()))?;
            if now.tree != p.whole {
                return Err(changed());
            }
            if let Some(g) = &p.git {
                let was = m.staged.get(&(p.at.clone() + "\n" + &r.path));
                if git::head(&of) != g.head
                    || git::branch(&of) != g.branch
                    || was != Some(&staged(&of))
                {
                    return Err(changed());
                }
            }
        }
    }
    Ok(())
}

/// Whether a folder of a move has the parcel of a session that is let go of by nobody yet.
pub(super) fn is_of(dir: &Path, session: &str) -> bool {
    !dir.join(GONE).exists() && made(dir).is_some_and(|m| m.take.session == session)
}

/// How the folders stand that a parcel was made of, and whose sessions it has.
pub(super) fn made_of(home: &Path, id: &str) -> Result<(Index, Vec<String>), String> {
    let m = made(&dir_of(home, id)?).ok_or("What was packed is gone")?;
    let ids = m.index.sessions.iter().map(|s| s.id.clone()).collect();
    Ok((m.index, ids))
}

/// Reads a piece of a parcel, and which sessions it is of.
///
/// # Errors
/// If there is no such parcel any more.
pub fn read_parcel(home: &Path, id: &str, at: u64, most: usize) -> Result<Vec<u8>, String> {
    let path = dir_of(home, id)?.join(PARCEL);
    let read = || -> io::Result<Vec<u8>> {
        let mut f = File::open(&path)?;
        f.seek(SeekFrom::Start(at))?;
        let mut out = Vec::new();
        f.take(most as u64).read_to_end(&mut out)?;
        Ok(out)
    };
    read().map_err(io_at(&path))
}
