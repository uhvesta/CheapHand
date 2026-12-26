//! Copies of a project's files from before and after each turn, so that a turn's changes can be
//! shown and taken back. They are trees in a Git repository of cheaphand's own, which never touches
//! the project's: its index, branches and stashes stay as they are.
//!
//! Not covered are files Git ignores, repositories inside the project, files over [`MOST_FILE`] and
//! everything outside the project. All of it blocks, so the engine calls it on threads for that.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File, Metadata, Permissions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cheaphand_protocol::FileChange;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::store::{no_room, no_way_in};
use crate::text::{count, cut_bytes, first_line};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum SnapError {
    #[error("git isn't installed")]
    NoGit,
    #[error("the disk is full")]
    Full,
    #[error("git {0}: {1}")]
    Git(String, String),
    #[error("{} can't be {what}", path.display())]
    Io { path: PathBuf, what: &'static str },
    #[error("the project has too many files, {0} with {1} bytes")]
    TooMuch(usize, String),
    #[error("{0} has changed in the meantime, so nothing was touched. Look again")]
    Changed(String),
    #[error("a copy that is needed is gone, so nothing was touched")]
    Gone,
}

/// A tree, and the files that couldn't go into it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Snap {
    pub tree: String,
    pub skipped: Vec<String>,
}

/// The files before and after one turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TurnFiles {
    pub before: Snap,
    pub after: Snap,
    /// Others may have had a hand in it, so all of it is shown as theirs.
    pub loose: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Plan {
    pub now: Snap,
    pub files: Vec<FileChange>,
    /// Files the turns changed that can't be taken back.
    pub left: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Restored {
    pub now: Snap,
    pub after: Snap,
    pub count: usize,
    pub failed: Vec<String>,
}

/// The copies kept of one project. It holds the project's lock, so that two sessions take turns.
#[derive(Debug)]
pub(crate) struct Shadow {
    root: PathBuf,
    dir: PathBuf,
    env: HashMap<String, String>,
    _lock: File,
}

/// Bigger files are left out.
const MOST_FILE: u64 = 10_485_760;
/// More of a diff than this isn't shown.
const MOST_DIFF: usize = 1_048_576;
/// And of the names of files that Git is given on its command line.
const MOST_ARGS: usize = 100_000;
/// A project that has more to copy at once is left alone.
const MOST_FILES: usize = 100_000;
const MOST_BYTES: u64 = 2_147_483_648;
/// Copies are kept for one such period and the one after it.
const PERIOD: Duration = Duration::from_secs(30 * 86_400);

/// The name that a project's copies are under.
pub(crate) fn shadow_name(root: &Path) -> String {
    // FNV-1a.
    let hash = root
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
    format!(
        "{}-{hash}",
        root.file_name().unwrap_or_default().to_string_lossy()
    )
}

fn io(path: &Path, what: &'static str) -> impl FnOnce(std::io::Error) -> SnapError {
    let path = path.to_owned();
    move |e| {
        if no_room(&e) {
            SnapError::Full
        } else {
            SnapError::Io { path, what }
        }
    }
}

fn joined<'a>(paths: impl IntoIterator<Item = &'a String>) -> String {
    paths.into_iter().fold(String::new(), |s, p| s + p + "\0")
}

impl Shadow {
    /// Opens the copies of the project at `root`, making a place for them if there is none.
    pub fn open(home: &Path, root: &Path) -> Result<Self, SnapError> {
        let ours = home.join("snapshots");
        let place = ours.join(shadow_name(root));
        let period = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            / PERIOD.as_secs();
        let dir = place.join(period.to_string());
        // It has copies of files that nobody else may be able to read where they are.
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&place)
            .map_err(io(&place, "made"))?;
        let at = place.join("cheaphand.lock");
        let lock = File::create(&at).map_err(io(&at, "written"))?;
        lock.lock().map_err(io(&at, "locked"))?;
        let mut env: HashMap<_, _> = crate::config::own_env()
            .into_iter()
            .filter(|(k, _)| !k.starts_with("GIT_"))
            .collect();
        env.insert("LC_ALL".to_owned(), "C".to_owned());
        let mut s = Self {
            root: root.to_owned(),
            dir,
            env,
            _lock: lock,
        };
        if s.dir.join("ready").exists() {
            s.own_env();
            // One that was killed left its own lock behind.
            let _ = fs::remove_file(s.dir.join("index.lock"));
            return Ok(s);
        }
        sweep_old(&ours, period);
        // What the project's own repository holds needn't be copied.
        let ask = |args: &[&str]| {
            s.git(args, "")
                .map(|t| t.trim().to_owned())
                .unwrap_or_default()
        };
        let theirs = ask(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "objects",
        ]);
        let format = Some(ask(&["rev-parse", "--show-object-format"]))
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| "sha1".to_owned());
        let ignored = ask(&["config", "--path", "core.excludesFile"]);
        let exclude = ask(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/exclude",
        ]);
        let last = place.join((period - 1).to_string()).join("objects");
        let sources: Vec<_> = [
            Some(theirs).filter(|t| !t.is_empty()),
            last.exists().then(|| last.display().to_string()),
        ]
        .into_iter()
        .flatten()
        .collect();
        s.leave_theirs();
        s.git(
            &[
                "init",
                "--quiet",
                "--bare",
                &format!("--object-format={format}"),
                &s.dir.to_string_lossy(),
            ],
            "",
        )?;
        s.own_env();
        for (key, value) in [
            ("core.bare", "false"),
            ("core.hooksPath", "/dev/null"),
            ("core.fsmonitor", "false"),
            ("core.autocrlf", "false"),
            ("core.compression", "1"),
            ("core.precomposeUnicode", "false"),
            ("gc.auto", "0"),
        ] {
            s.git(&["config", key, value], "")?;
        }
        // Without one of the user's own, Git's usual place for their rules holds.
        if !ignored.is_empty() {
            s.git(&["config", "core.excludesFile", &ignored], "")?;
        }
        let exclude = if exclude.is_empty() {
            String::new()
        } else {
            fs::read_to_string(exclude).unwrap_or_default()
        };
        for (file, text) in [
            ("objects/info/alternates", sources.join("\n") + "\n"),
            ("info/exclude", exclude),
            // The files as they are, whatever the project has Git turn them into.
            (
                "info/attributes",
                "* -text -filter -ident -working-tree-encoding\n".to_owned(),
            ),
            ("ready", format!("{}\n", root.display())),
        ] {
            let at = s.dir.join(file);
            if let Some(d) = at.parent() {
                fs::create_dir_all(d).map_err(io(d, "made"))?;
            }
            fs::write(&at, text).map_err(io(&at, "written"))?;
        }
        Ok(s)
    }

    /// From here on nothing that the user has set up for Git holds.
    fn leave_theirs(&mut self) {
        for (k, v) in [
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
        ] {
            self.env.insert(k.to_owned(), v.to_owned());
        }
    }

    /// From here on Git works on cheaphand's repository.
    fn own_env(&mut self) {
        self.leave_theirs();
        self.env.insert(
            "GIT_DIR".to_owned(),
            self.dir.to_string_lossy().into_owned(),
        );
        self.env.insert(
            "GIT_WORK_TREE".to_owned(),
            self.root.to_string_lossy().into_owned(),
        );
    }

    fn git(&self, args: &[&str], input: &str) -> Result<String, SnapError> {
        self.git_at(args, input, None)
    }

    /// Runs Git, with an index of its own if one is named, and answers what it wrote.
    fn git_at(
        &self,
        args: &[&str],
        input: &str,
        index: Option<&Path>,
    ) -> Result<String, SnapError> {
        let mut cmd = Command::new("git");
        cmd.args(args)
            .current_dir(&self.root)
            .env_clear()
            .envs(&self.env);
        cmd.envs(index.map(|i| ("GIT_INDEX_FILE", i)));
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|_| {
            // It says the same of a folder that is gone.
            if no_way_in(&self.root).is_none() {
                SnapError::NoGit
            } else {
                SnapError::Io {
                    path: self.root.clone(),
                    what: "entered",
                }
            }
        })?;
        let mut stdin = child.stdin.take();
        // Names go in while others come out, so that neither waits for the other.
        let out = std::thread::scope(|scope| {
            scope.spawn(move || stdin.as_mut().map(|i| i.write_all(input.as_bytes())));
            child.wait_with_output()
        });
        let out = out.map_err(|_| SnapError::NoGit)?;
        if !out.status.success() {
            if String::from_utf8_lossy(&out.stderr).contains("No space left") {
                return Err(SnapError::Full);
            }
            let said = first_line(&String::from_utf8_lossy(&out.stderr), 200);
            return Err(SnapError::Git(
                args[0].to_owned(),
                if said.is_empty() {
                    "it failed".to_owned()
                } else {
                    said
                },
            ));
        }
        // A name that isn't UTF-8 turns up changed, isn't found under it, and so stays out.
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn look(&self, path: &str) -> Option<Metadata> {
        fs::symlink_metadata(self.root.join(path)).ok()
    }

    /// Copies what changed since the last time, and names the tree of it all.
    pub fn take(&self) -> Result<Snap, SnapError> {
        let list = [
            "ls-files",
            "-z",
            "--others",
            "--modified",
            "--exclude-standard",
        ];
        let listed = self.git(&list, "").or_else(|e| {
            // A crash can damage the index. It only spares work, and without one all is read anew.
            let index = self.dir.join("index");
            if matches!(e, SnapError::Git(..)) && fs::remove_file(index).is_ok() {
                return self.git(&list, "");
            }
            Err(e)
        })?;
        let (mut gone, mut there, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
        let mut links = HashMap::new();
        let mut bytes = 0;
        // With a slash at its end it is a repository of its own.
        for path in listed
            .split('\0')
            .filter(|p| !p.is_empty() && !p.ends_with('/'))
            .map(str::to_owned)
        {
            match self
                .look(&path)
                .filter(|_| !self.behind_link(&path, &mut links))
            {
                Some(m) if m.is_symlink() || (m.is_file() && m.len() <= MOST_FILE) => {
                    bytes += m.len();
                    there.push(path);
                }
                Some(m) if !m.is_dir() => {
                    skipped.push(path.clone());
                    gone.push(path);
                }
                _ => gone.push(path),
            }
        }
        if there.len() > MOST_FILES || bytes > MOST_BYTES {
            return Err(SnapError::TooMuch(there.len(), count(bytes)));
        }
        let remove = ["update-index", "-z", "--force-remove", "--stdin"];
        let add = ["update-index", "-z", "--add", "--replace", "--stdin"];
        if !gone.is_empty() {
            self.git(&remove, &joined(&gone))?;
        }
        if !there.is_empty() && self.git(&add, &joined(&there)).is_err() {
            // Some can't be read, or went away in the meantime.
            let can = |p: &String| {
                self.look(p).is_some_and(|m| m.is_symlink())
                    || File::open(self.root.join(p)).is_ok()
            };
            let (can, cannot): (Vec<_>, Vec<_>) = there.into_iter().partition(can);
            skipped.extend(cannot);
            self.git(&remove, &joined(&skipped))?;
            self.git(&add, &joined(&can))?;
        }
        Ok(Snap {
            tree: self.git(&["write-tree"], "")?.trim().to_owned(),
            skipped,
        })
    }

    /// The repositories within, by their paths, which no copy has.
    pub fn inner(&self) -> Result<Vec<String>, SnapError> {
        let args = ["ls-files", "-z", "--others", "--exclude-standard"];
        let all = self.git(&args, "")?;
        let dirs = all.split('\0').filter_map(|p| p.strip_suffix('/'));
        Ok(dirs.map(str::to_owned).collect())
    }

    /// Whether there is such a copy, at least its top.
    pub fn has(&self, tree: &str) -> bool {
        self.git(&["cat-file", "-e", tree], "").is_ok()
    }

    /// Whether a file is as a tree has it, also one that Git ignores.
    pub fn is_at(&self, tree: &str, path: &str) -> bool {
        let entry = self.git(&["ls-tree", "-z", tree, "--", path], "");
        let entry = entry.unwrap_or_default();
        let id = entry.split([' ', '\t']).nth(2).unwrap_or_default();
        let own = match self.look(path) {
            Some(m) if m.is_symlink() => return !id.is_empty(),
            Some(_) => self.git(&["hash-object", "--no-filters", "--", path], ""),
            None => return id.is_empty(),
        };
        own.is_ok_and(|o| o.trim() == id)
    }

    /// The files of a tree, by their paths.
    pub fn files(&self, tree: &str) -> Result<Vec<String>, SnapError> {
        let all = self.git(&["ls-tree", "-r", "-z", "--name-only", tree], "")?;
        let all = all.split('\0').filter(|p| !p.is_empty());
        Ok(all.map(str::to_owned).collect())
    }

    /// The same tree without these files.
    pub fn without(&self, tree: &str, paths: &[String]) -> Result<String, SnapError> {
        let index = self.dir.join("without-index");
        let _ = fs::remove_file(&index);
        self.git_at(&["read-tree", tree], "", Some(&index))?;
        let remove = ["update-index", "-z", "--force-remove", "--stdin"];
        self.git_at(&remove, &joined(paths), Some(&index))?;
        let new = self.git_at(&["write-tree"], "", Some(&index))?;
        let _ = fs::remove_file(&index);
        Ok(new.trim().to_owned())
    }

    /// Writes what these trees hold into one file, but not what the objects `known` hold.
    pub fn pack(&self, trees: &[&str], known: &[&str], to: &Path) -> Result<(), SnapError> {
        let own = trees.iter().map(|t| format!("{t}\n"));
        let known = known.iter().map(|t| format!("^{t}\n"));
        let list: String = own.chain(known).collect();
        let base = to.display().to_string();
        let args = PACK.iter().copied();
        let args: Vec<_> = args.chain(["--stdout"]).collect();
        let out = File::create(to).map_err(io(to, "written"))?;
        let mut cmd = Command::new("git");
        cmd.args(&args)
            .current_dir(&self.root)
            .env_clear()
            .envs(&self.env)
            .stdin(Stdio::piped())
            .stdout(out)
            .stderr(Stdio::piped());
        run_with(cmd, list.as_bytes()).map_err(|why| SnapError::Git(base, why))
    }

    /// Takes in what [`Shadow::pack`] wrote elsewhere.
    pub fn unpack(&self, from: &Path) -> Result<(), SnapError> {
        let input = File::open(from).map_err(io(from, "read"))?;
        let mut cmd = Command::new("git");
        cmd.args(UNPACK)
            .current_dir(&self.root)
            .env_clear()
            .envs(&self.env)
            .stdin(input)
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        run_with(cmd, b"").map_err(|why| SnapError::Git("index-pack".to_owned(), why))
    }

    /// Whether a folder on the way to `path` is a link now, so that what is there is another file.
    fn behind_link(&self, path: &str, known: &mut HashMap<String, bool>) -> bool {
        let Some((dir, _)) = path.rsplit_once('/') else {
            return false;
        };
        if let Some(k) = known.get(dir) {
            return *k;
        }
        let link = self.behind_link(dir, known) || self.look(dir).is_some_and(|m| m.is_symlink());
        known.insert(dir.to_owned(), link);
        link
    }

    /// What happened to the files on the way from tree `a` to tree `b`.
    pub fn changes(&self, a: &str, b: &str) -> Result<Vec<FileChange>, SnapError> {
        if a == b {
            return Ok(Vec::new());
        }
        let args = [
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--raw",
            "--numstat",
            a,
            b,
        ];
        Ok(read_changes(&self.git(&args, "")?))
    }

    /// The changes as text, of the files `of` if there are any.
    pub fn diff(&self, a: &str, b: &str, of: &[String]) -> Result<String, SnapError> {
        if a == b {
            return Ok(String::new());
        }
        let mut args = vec![
            "--literal-pathspecs",
            "diff-tree",
            "-r",
            "-p",
            "-M",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            a,
            b,
            "--",
        ];
        // More than a command line holds are not told apart.
        if of.iter().map(String::len).sum::<usize>() < MOST_ARGS {
            args.extend(of.iter().map(String::as_str));
        }
        let text = self.git(&args, "")?;
        Ok(cut_bytes(&text, MOST_DIFF))
    }

    /// What taking back `turns`, the oldest first, would do to the files as they are now.
    pub fn plan(&self, turns: &[TurnFiles]) -> Result<Plan, SnapError> {
        let now = self.take()?;
        let mut plan = Plan {
            now: now.clone(),
            ..Plan::default()
        };
        let Some(first) = turns.first() else {
            return Ok(plan);
        };
        // What the turns touched, and what changed outside them.
        let (mut touched, mut others, mut hidden) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        let mut rules = false;
        for (i, t) in turns.iter().enumerate() {
            for c in self.changes(&t.before.tree, &t.after.tree)? {
                rules |= c.path.rsplit('/').next() == Some(".gitignore");
                if t.loose {
                    others.insert(c.path.clone());
                }
                touched.insert(c.path);
            }
            let next = turns.get(i + 1).map_or(&now, |n| &n.before);
            others.extend(
                self.changes(&t.after.tree, &next.tree)?
                    .into_iter()
                    .map(|c| c.path),
            );
            hidden.extend(
                [&t.before, &t.after, next]
                    .into_iter()
                    .flat_map(|s| s.skipped.iter().cloned()),
            );
        }
        for c in self
            .changes(&now.tree, &first.before.tree)?
            .into_iter()
            .filter(|c| touched.contains(&c.path))
        {
            if hidden.contains(&c.path) {
                plan.left.push(c.path);
                continue;
            }
            // Where the rules on what Git ignores changed, a file that looks new may have been there.
            let mine = others.contains(&c.path) || (rules && c.kind == "deleted");
            plan.files.push(FileChange { mine, ..c });
        }
        Ok(plan)
    }

    /// Makes `paths` what they were in the tree `to`. `seen` is the tree the user decided on: when
    /// one of the files has changed since, nothing is done.
    pub fn restore(&self, to: &str, seen: &str, paths: &[String]) -> Result<Restored, SnapError> {
        let want: BTreeSet<_> = paths.iter().collect();
        let now = self.take()?;
        if let Some(c) = self
            .changes(seen, &now.tree)?
            .into_iter()
            .find(|c| want.contains(&c.path))
        {
            return Err(SnapError::Changed(c.path));
        }
        let changes = self
            .changes(&now.tree, to)?
            .into_iter()
            .filter(|c| want.contains(&c.path));
        let (gone, back): (Vec<_>, Vec<_>) = changes.partition(|c| c.kind == "deleted");
        let back: Vec<_> = back.into_iter().map(|c| c.path).collect();
        // Git keeps only whether a file is a program; who may read it is taken from the one it replaces.
        let modes: Vec<_> = back
            .iter()
            .filter_map(|p| {
                Some((
                    p,
                    self.look(p).filter(Metadata::is_file)?.permissions().mode() & 0o666,
                ))
            })
            .collect();
        if !back.is_empty() {
            // A tree of its own to take them from; it also shows that their contents are still there.
            let index = self.dir.join("restore-index");
            let _ = fs::remove_file(&index);
            self.git_at(&["read-tree", to], "", Some(&index))?;
            let staged = self.git_at(&["ls-files", "-z", "--stage"], "", Some(&index))?;
            let ids = staged
                .split('\0')
                .filter_map(|l| l.split_once('\t'))
                .filter(|(_, p)| want.contains(&(*p).to_owned()));
            let ids: String = ids
                .filter_map(|(meta, _)| meta.split(' ').nth(1))
                .map(|id| format!("{id}\n"))
                .collect();
            if self
                .git(&["cat-file", "--batch-check"], &ids)?
                .lines()
                .any(|l| l.ends_with(" missing"))
            {
                return Err(SnapError::Gone);
            }
            gone.iter().for_each(|c| self.drop_file(&c.path));
            // What it couldn't put back shows in the comparison below.
            let _ = self.git_at(
                &["checkout-index", "-f", "-q", "-z", "--stdin"],
                &joined(&back),
                Some(&index),
            );
            let _ = fs::remove_file(&index);
            for (p, bits) in modes {
                if let Some(m) = self.look(p).filter(Metadata::is_file) {
                    let mode = bits | (m.permissions().mode() & 0o111);
                    let _ = fs::set_permissions(self.root.join(p), Permissions::from_mode(mode));
                }
            }
        } else {
            gone.iter().for_each(|c| self.drop_file(&c.path));
        }
        let after = self.take()?;
        let failed: Vec<_> = self
            .changes(&after.tree, to)?
            .into_iter()
            .map(|c| c.path)
            .filter(|p| want.contains(p))
            .collect();
        let count = (back.len() + gone.len()).saturating_sub(failed.len());
        Ok(Restored {
            now,
            after,
            count,
            failed,
        })
    }

    /// Removes a file, and the folders that are empty without it.
    fn drop_file(&self, path: &str) {
        if fs::remove_file(self.root.join(path)).is_err() {
            return;
        }
        // One that holds something stays, because it can't be removed.
        let mut dir = Path::new(path).parent();
        while let Some(d) = dir.filter(|d| !d.as_os_str().is_empty()) {
            if fs::remove_dir(self.root.join(d)).is_err() {
                return;
            }
            dir = d.parent();
        }
    }
}

/// What Git is asked with to write objects into one file, without what whoever reads it has.
pub(crate) const PACK: [&str; 5] = [
    "pack-objects",
    "--revs",
    "--thin",
    "--delta-base-offset",
    "-q",
];
/// And to take them in.
pub(crate) const UNPACK: [&str; 3] = ["index-pack", "--stdin", "--fix-thin"];

/// Runs Git with this on its input, and says why it failed.
pub(crate) fn run_with(mut cmd: Command, input: &[u8]) -> Result<(), String> {
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("git can't be started: {e}"))?;
    let mut stdin = child.stdin.take();
    let out = std::thread::scope(|scope| {
        scope.spawn(move || stdin.as_mut().map(|i| i.write_all(input)));
        child.wait_with_output()
    });
    let out = out.map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let last = said.lines().rfind(|l| !l.trim().is_empty());
    Err(first_line(last.unwrap_or("it failed"), 200))
}

/// Removes copies that are older than the last period.
fn sweep_old(ours: &Path, period: u64) {
    for d in fs::read_dir(ours)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|p| fs::read_dir(p.path()).ok())
        .flatten()
        .flatten()
    {
        let n = d.file_name().to_string_lossy().parse::<u64>();
        if n.is_ok_and(|n| n + 1 < period) {
            let _ = fs::remove_dir_all(d.path());
        }
    }
}

/// Reads `git diff-tree --raw --numstat -z`: first a line and a name for each file, then the counts.
fn read_changes(text: &str) -> Vec<FileChange> {
    let mut out: Vec<FileChange> = Vec::new();
    let mut at = HashMap::new();
    let mut words = text.split('\0');
    while let Some(w) = words.next() {
        if w.starts_with(':') && !w.contains('\t') {
            let Some(path) = words.next() else { break };
            let kind = match w.rsplit(' ').next() {
                Some("A") => "added",
                Some("D") => "deleted",
                _ => "changed",
            };
            at.insert(path, out.len());
            out.push(FileChange {
                path: path.to_owned(),
                kind: kind.to_owned(),
                ..FileChange::default()
            });
        } else {
            let mut parts = w.splitn(3, '\t');
            let (Some(add), Some(del), Some(name)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if let Some(c) = at.get(name).and_then(|i| out.get_mut(*i)) {
                (c.add, c.del) = (
                    add.parse().unwrap_or_default(),
                    del.parse().unwrap_or_default(),
                );
            }
        }
    }
    out
}

/// How long a project that couldn't have copies is left alone. Its files may be fewer by then, or the
/// machine less busy.
const OFF: Duration = Duration::from_secs(86_400);

/// Whether a project can't have copies, written down so that not every session tries.
pub(crate) fn off_mark(home: &Path, root: &Path) -> PathBuf {
    home.join("snapshots")
        .join(format!("{}.off", shadow_name(root)))
}

/// Why the project can't have copies, or nothing where that is long ago.
pub(crate) fn read_mark(path: &Path) -> String {
    let mut s = String::new();
    let since = fs::metadata(path).and_then(|m| m.modified());
    if since.is_ok_and(|t| t.elapsed().is_ok_and(|e| e > OFF)) {
        return s;
    }
    let _ = File::open(path).and_then(|f| f.take(1000).read_to_string(&mut s));
    // Earlier versions wrote down what may be over by now.
    if s.starts_with("git ") {
        s.clear();
    }
    s.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Yard {
        _dir: tempfile::TempDir,
        at: PathBuf,
        home: PathBuf,
        root: PathBuf,
    }

    const GIT: &str = "git init -q . && git config user.email a@b && git config user.name a";

    impl Yard {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let at = dir.path().canonicalize().unwrap();
            let (home, root) = (at.join("home"), at.join("work"));
            fs::create_dir(&home).unwrap();
            fs::create_dir(&root).unwrap();
            Self {
                _dir: dir,
                at,
                home,
                root,
            }
        }

        /// Runs a shell command in the project.
        fn sh(&self, line: &str) -> String {
            let o = Command::new("sh")
                .args(["-c", line])
                .current_dir(&self.root)
                .output()
                .unwrap();
            String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
        }

        fn shadow(&self) -> Shadow {
            Shadow::open(&self.home, &self.root).unwrap()
        }
    }

    fn turn(before: &Snap, after: &Snap) -> TurnFiles {
        TurnFiles {
            before: before.clone(),
            after: after.clone(),
            loose: false,
        }
    }

    fn names(list: &[FileChange]) -> String {
        let one = |c: &FileChange| {
            format!(
                "{} {} +{} -{}{}",
                c.kind,
                c.path,
                c.add,
                c.del,
                if c.mine { " mine" } else { "" }
            )
        };
        list.iter().map(one).collect::<Vec<_>>().join(", ")
    }

    fn own(p: &Plan) -> Vec<String> {
        p.files
            .iter()
            .filter(|c| !c.mine)
            .map(|c| c.path.clone())
            .collect()
    }

    #[test]
    fn a_turn_is_taken_back_and_that_is_taken_back_too() {
        let y = Yard::new();
        y.sh(&format!("{GIT}; printf 'one\\n' >a; printf 'x\\n' >'odd name\n\"é'; mkdir d; echo 1 >d/deep; echo '*.log' >.gitignore; echo l >x.log; git add a; git commit -qm m; chmod 600 a"));
        let look =
            "git status --porcelain -z | od -c; git log --oneline; ls -la .git/objects | wc -l";
        let status = y.sh(look);
        let s = y.shadow();
        let before = s.take().unwrap();
        assert!(before.skipped.is_empty());
        let mode = fs::metadata(y.home.join("snapshots"))
            .unwrap()
            .permissions();
        assert_eq!(mode.mode() & 0o777, 0o700);
        y.sh("printf 'one\\ntwo\\n' >a; rm -r d; mkdir new; echo n >new/f; echo more >>x.log; printf 'y\\n' >'odd name\n\"é'");
        let after = s.take().unwrap();
        let changes = s.changes(&before.tree, &after.tree).unwrap();
        assert_eq!(
            names(&changes),
            "changed a +1 -0, deleted d/deep +0 -1, added new/f +1 -0, changed odd name\n\"é +1 -1"
        );
        assert!(
            s.diff(&before.tree, &after.tree, &[])
                .unwrap()
                .contains("+two")
        );
        let p = s.plan(&[turn(&before, &after)]).unwrap();
        assert!(own(&p).len() == 4 && p.left.is_empty());
        let r = s.restore(&before.tree, &p.now.tree, &own(&p)).unwrap();
        assert!(r.count == 4 && r.failed.is_empty() && r.after.tree == before.tree);
        assert_eq!(y.sh("cat a d/deep x.log"), "one\n1\nl\nmore\n");
        assert!(!y.root.join("new").exists());
        assert_eq!(
            fs::metadata(y.root.join("a")).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // The project's own repository saw nothing of it but the files.
        assert_eq!(y.sh(look), status);
        let back = s.plan(&[turn(&r.now, &r.after)]).unwrap();
        let again = s.restore(&r.now.tree, &back.now.tree, &own(&back)).unwrap();
        assert!(again.after.tree == after.tree && !y.root.join("d").exists());
    }

    #[test]
    fn what_others_changed_is_told_apart_and_a_late_change_stops_it() {
        let y = Yard::new();
        // No repository of its own, which is fine.
        y.sh("for f in a b c other; do echo 1 >$f; done");
        let s = y.shadow();
        let looks = [
            "true",
            "echo 2 >a; echo 2 >b",
            "echo mine >b; echo mine >other",
            "echo 3 >c; echo 3 >a",
        ]
        .map(|c| {
            y.sh(c);
            s.take().unwrap()
        });
        let turns = [turn(&looks[0], &looks[1]), turn(&looks[2], &looks[3])];
        let p = s.plan(&turns).unwrap();
        assert_eq!(
            names(&p.files),
            "changed a +1 -1, changed b +1 -1 mine, changed c +1 -1"
        );
        y.sh("echo late >a");
        let got = s.restore(&looks[0].tree, &p.now.tree, &["a".into(), "c".into()]);
        assert_eq!(got.unwrap_err(), SnapError::Changed("a".into()));
        assert_eq!(y.sh("cat a b c other"), "late\nmine\n3\nmine\n");
        let q = s.plan(&turns).unwrap();
        assert_eq!(
            names(&q.files),
            "changed a +1 -1 mine, changed b +1 -1 mine, changed c +1 -1"
        );
        assert_eq!(
            s.restore(&looks[0].tree, &q.now.tree, &["c".into()])
                .unwrap()
                .count,
            1
        );
        assert_eq!(y.sh("cat a b c other"), "late\nmine\n1\nmine\n");
    }

    #[test]
    fn links_big_files_nested_repositories_and_odd_things_are_dealt_with() {
        let y = Yard::new();
        y.sh(&format!("{GIT}; mkdir out; echo safe >out/f; ln -s out link; echo '* text eol=crlf' >.gitattributes; printf 'a\\r\\nb\\n' >mixed; head -c 11000000 /dev/zero >big; mkdir sub; cd sub; {GIT}; echo s >s; cd ..; mkfifo pipe; echo '#!/bin/sh' >run; chmod +x run; echo a >was-file; mkdir was-dir; echo a >was-dir/x"));
        let s = y.shadow();
        let before = s.take().unwrap();
        assert_eq!(before.skipped, ["big"]);
        y.sh("rm link; mkdir link; echo in >link/f; printf 'gone' >mixed; echo small >big; rm run; echo t >sub/s; rm was-file; mkdir was-file; echo b >was-file/y; rm -r was-dir; echo b >was-dir");
        let after = s.take().unwrap();
        let p = s.plan(&[turn(&before, &after)]).unwrap();
        assert_eq!(p.left, ["big"]);
        assert!(
            s.restore(&before.tree, &p.now.tree, &own(&p))
                .unwrap()
                .failed
                .is_empty()
        );
        let got = y.sh("readlink link; cat out/f; od -An -c mixed | tr -d ' \\n'; cat big sub/s was-file was-dir/x; test -x run && echo x");
        assert_eq!(got, "out\nsafe\na\\r\\nb\\nsmall\nt\na\na\nx\n");
    }

    #[test]
    fn a_changed_gitignore_makes_new_looking_files_the_users() {
        let y = Yard::new();
        y.sh(&format!("{GIT}; echo secret >.gitignore; echo key >secret"));
        let s = y.shadow();
        let before = s.take().unwrap();
        y.sh("rm .gitignore");
        let after = s.take().unwrap();
        let p = s.plan(&[turn(&before, &after)]).unwrap();
        assert_eq!(
            names(&p.files),
            "added .gitignore +1 -0, deleted secret +0 -1 mine"
        );
    }

    const NAMES: [&str; 5] = ["a", "b", "d/c", "d/e/f", "g h"];

    /// What each file holds, where 0 stands for no file.
    fn look(y: &Yard) -> [u64; 5] {
        NAMES.map(|n| fs::read_to_string(y.root.join(n)).map_or(0, |t| t.trim().parse().unwrap()))
    }

    /// Changes some files, by chance.
    fn stir(y: &Yard, seed: u64) {
        let mut x = seed;
        for (i, n) in NAMES.iter().enumerate() {
            // SplitMix64.
            x = x.wrapping_add(0x9e37_79b9_7f4a_7c15).wrapping_add(i as u64);
            let mut z = x;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            if !z.is_multiple_of(3) {
                continue;
            }
            let at = y.root.join(n);
            match z / 7 % 4 {
                0 => drop(fs::remove_file(at)),
                to => {
                    fs::create_dir_all(at.parent().unwrap()).unwrap();
                    fs::write(at, format!("{to}\n")).unwrap();
                }
            }
        }
    }

    #[test]
    fn copies_go_on_after_a_crash_that_damaged_the_index() {
        let y = Yard::new();
        y.sh("echo a > a; echo b > b");
        let s = Shadow::open(&y.home, &y.root).unwrap();
        let before = s.take().unwrap();
        for damaged in ["", "DIRC"] {
            fs::write(s.dir.join("index"), damaged).unwrap();
            assert_eq!(s.take().unwrap(), before);
        }
        y.sh("echo c > a");
        let after = s.take().unwrap();
        let changed = s.changes(&before.tree, &after.tree).unwrap();
        assert_eq!(changed.len(), 1);
    }

    #[test]
    fn a_rewind_touches_only_what_the_turns_changed_and_can_be_taken_back() {
        std::thread::scope(|scope| {
            for seed in 1..13 {
                scope.spawn(move || {
                    let y = Yard::new();
                    let s = y.shadow();
                    stir(&y, seed * 1000);
                    let (mut turns, mut looks) = (Vec::new(), Vec::new());
                    for t in 0..3 {
                        looks.push(look(&y));
                        let before = s.take().unwrap();
                        stir(&y, seed * 1000 + t * 10 + 1);
                        looks.push(look(&y));
                        turns.push(turn(&before, &s.take().unwrap()));
                        if t % 2 == seed % 2 {
                            stir(&y, seed * 1000 + t * 10 + 2);
                        }
                    }
                    looks.push(look(&y));
                    let from = (seed % 3) as usize;
                    let p = s.plan(&turns[from..]).unwrap();
                    let r = s
                        .restore(&turns[from].before.tree, &p.now.tree, &own(&p))
                        .unwrap();
                    assert!(r.failed.is_empty());
                    let got = look(&y);
                    for i in 0..NAMES.len() {
                        let touched = (from..3).any(|t| looks[t * 2][i] != looks[t * 2 + 1][i]);
                        let foreign = (from..3).any(|t| looks[t * 2 + 1][i] != looks[t * 2 + 2][i]);
                        let want = if touched && !foreign {
                            looks[from * 2][i]
                        } else {
                            looks[6][i]
                        };
                        assert_eq!(got[i], want, "seed {seed}, {}", NAMES[i]);
                    }
                    let back = s.plan(&[turn(&r.now, &r.after)]).unwrap();
                    s.restore(&r.now.tree, &back.now.tree, &own(&back)).unwrap();
                    assert_eq!(look(&y), looks[6]);
                });
            }
        });
    }

    #[test]
    fn programs_that_a_projects_git_settings_name_arent_run() {
        let y = Yard::new();
        let trap = format!("touch {}/sprung", y.at.display());
        y.sh(&format!("{GIT}; for k in core.fsmonitor filter.e.clean filter.e.smudge diff.e.command diff.e.textconv; do git config $k '{trap}'; done; mkdir h; printf '#!/bin/sh\\n{trap}\\n' >h/post-index-change; chmod +x h/post-index-change; git config core.hooksPath h; echo '* filter=e diff=e' >.gitattributes; echo 1 >a; rm -f {}/sprung", y.at.display()));
        let s = y.shadow();
        let before = s.take().unwrap();
        fs::write(y.root.join("a"), "2\n").unwrap();
        let after = s.take().unwrap();
        let text = |of: &[String]| s.diff(&before.tree, &after.tree, of).unwrap();
        assert!(text(&[]).contains("+2"));
        assert!(!text(&["no such file".into()]).contains("+2"));
        assert_eq!(
            s.restore(&before.tree, &after.tree, &["a".into()])
                .unwrap()
                .count,
            1
        );
        assert!(crate::files::project_files(&y.root).contains(&"a".to_owned()));
        assert!(!y.at.join("sprung").exists());
    }
}
