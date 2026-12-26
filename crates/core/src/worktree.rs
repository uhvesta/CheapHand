//! Git worktrees: a branch in a folder of its own, so that several sessions can work on one
//! repository without getting in each other's way.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use thiserror::Error;

use crate::checkout::branch_at;

#[derive(Debug, Error)]
pub enum WorktreeError {
    #[error("{0} isn't in a Git repository, so there is no worktree to make")]
    NoRepository(PathBuf),
    #[error("{0:?} is no name for a branch")]
    Name(String),
    #[error("The worktree {at} can't be made: {why}")]
    Git { at: PathBuf, why: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub at: PathBuf,
    pub branch: String,
    /// It was there already.
    pub known: bool,
}

/// The repository that a worktree at `root` belongs to, or `root` itself.
///
/// What is trusted in the repository holds in its worktrees too, so its word counts and not only
/// that of the folder: a `.git` file that came with a download can name any repository.
pub fn main_repository(root: &Path) -> PathBuf {
    let main = || {
        let link = fs::read_to_string(root.join(".git")).ok()?;
        // REPOSITORY/.git/worktrees/NAME
        let git = root.join(link.trim().strip_prefix("gitdir: ")?);
        let of = git.parent().filter(|p| p.ends_with(".git/worktrees"))?;
        let back = fs::read_to_string(git.join("gitdir")).ok()?;
        let back = git.join(back.trim());
        let same = back.ends_with(".git")
            && fs::canonicalize(back.parent()?).ok()? == fs::canonicalize(root).ok()?;
        same.then(|| of.parent()?.parent().map(Path::to_owned))?
    };
    main().unwrap_or_else(|| root.to_owned())
}

/// The repository that a folder is in, by a name that all its clones and worktrees share if it is on
/// a server: `github.com/OWNER/REPO`. Otherwise it is its folder, and outside of any it is empty.
pub fn repository_of(cwd: &Path) -> String {
    match address_of(cwd) {
        Some((_, Some(address))) => address.to_lowercase(),
        Some((main, None)) => main.display().to_string(),
        None => String::new(),
    }
}

/// Where a folder is on GitHub: `OWNER/REPO`, and the branch that is checked out if it was seen
/// there. Both are empty for one that isn't.
pub fn on_github(cwd: &Path) -> (String, String) {
    let address = address_of(cwd).and_then(|(_, a)| a).unwrap_or_default();
    let repo = match address.split_once('/') {
        Some((host, repo)) if host.eq_ignore_ascii_case("github.com") => repo.to_owned(),
        _ => return Default::default(),
    };
    let branch = branch_at(cwd);
    let there = format!("refs/remotes/origin/{branch}");
    let there = !branch.is_empty() && git(cwd, &["rev-parse", "--verify", "-q", &there]).is_ok();
    (repo, if there { branch } else { String::new() })
}

/// The main folder of the repository that a folder is in, and its address on a server as
/// `HOST/OWNER/REPO` if it has one.
fn address_of(cwd: &Path) -> Option<(PathBuf, Option<String>)> {
    let root = cwd.ancestors().find(|a| a.join(".git").exists())?;
    let main = main_repository(root);
    let config = fs::read_to_string(main.join(".git/config")).unwrap_or_default();
    let mut lines = config.lines().map(str::trim);
    let url = lines
        .find(|l| *l == "[remote \"origin\"]")
        .and_then(|_| {
            lines
                .take_while(|l| !l.starts_with('['))
                .find_map(|l| l.strip_prefix("url"))
        })
        .and_then(|l| l.trim_start().strip_prefix('='));
    let Some(url) = url.map(str::trim).filter(|u| !u.is_empty()) else {
        return Some((main, None));
    };
    // `git@HOST:OWNER/REPO.git`, `ssh://git@HOST/OWNER/REPO` and `https://HOST/OWNER/REPO` are one.
    let bare = url.split_once("://").map_or(url, |(_, rest)| rest);
    let bare = bare.rsplit_once('@').map_or(bare, |(_, rest)| rest);
    let bare = bare.trim_end_matches('/');
    let bare = bare.strip_suffix(".git").unwrap_or(bare);
    Some((main, Some(bare.replacen(':', "/", 1))))
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("git can't be started: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// The worktree of the branch `name`, beside the repository in `REPOSITORY.worktrees/NAME`. A new
/// branch begins where the present one is.
pub fn open_worktree(cwd: &Path, name: &str) -> Result<Worktree, WorktreeError> {
    let root = git(cwd, &["rev-parse", "--show-toplevel"]);
    let root = root.map_err(|_| WorktreeError::NoRepository(cwd.to_owned()))?;
    let main = main_repository(Path::new(&root));
    if name.starts_with('-') || git(&main, &["check-ref-format", "--branch", name]).is_err() {
        return Err(WorktreeError::Name(name.to_owned()));
    }
    let repository = main.file_name().unwrap_or_default().to_string_lossy();
    let folder = format!("{repository}.worktrees");
    let at = main.with_file_name(folder).join(name.replace('/', "-"));
    let tree = |known| Worktree {
        at: at.clone(),
        branch: name.to_owned(),
        known,
    };
    if at.join(".git").exists() {
        return Ok(tree(true));
    }
    let path = at.to_string_lossy();
    let there = format!("refs/heads/{name}");
    let made = if git(&main, &["show-ref", "--verify", "--quiet", &there]).is_ok() {
        git(&main, &["worktree", "add", &path, name])
    } else {
        // Where the user is, which may be a worktree itself.
        git(cwd, &["worktree", "add", "-b", name, &path])
    };
    made.map_err(|why| WorktreeError::Git {
        at: at.clone(),
        why,
    })?;
    copy_included(&main, &at);
    Ok(tree(false))
}

/// Copies the files Git ignores that `.worktreeinclude` asks for, such as `.env`.
fn copy_included(main: &Path, at: &Path) {
    let list = main.join(".worktreeinclude");
    if !list.is_file() {
        return;
    }
    let from = format!("--exclude-from={}", list.display());
    let wanted = git(main, &["ls-files", "--others", "--ignored", "-z", &from]);
    let ignored = git(
        main,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "-z",
            "--exclude-standard",
        ],
    );
    let (Ok(wanted), Ok(ignored)) = (wanted, ignored) else {
        return;
    };
    let ignored: Vec<_> = ignored.split('\0').collect();
    for f in wanted
        .split('\0')
        .filter(|f| !f.is_empty() && ignored.contains(f))
    {
        let to = at.join(f);
        if let Some(dir) = to.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::copy(main.join(f), to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_and_worktrees_are_of_one_repository() {
        let t = tempfile::tempdir().unwrap();
        let make = |name: &str, url: &str| {
            let at = t.path().join(name);
            fs::create_dir_all(at.join(".git")).unwrap();
            fs::create_dir_all(at.join("src")).unwrap();
            let remote = format!(
                "[core]\n\tbare = false\n[remote \"origin\"]\n\tfetch = x\n\turl = {url}\n[branch \"main\"]\n"
            );
            let text = if url.is_empty() { "[core]\n" } else { &remote };
            fs::write(at.join(".git/config"), text).unwrap();
            at
        };
        let one = make("a", "git@github.com:Me/Shop.git");
        for url in [
            "https://github.com/me/shop",
            "https://token@github.com/Me/Shop.git/",
            "ssh://git@github.com/me/shop.git",
        ] {
            assert_eq!(
                repository_of(&make("b", url)),
                "github.com/me/shop",
                "{url}"
            );
        }
        assert_eq!(repository_of(&one.join("src")), "github.com/me/shop");
        let local = make("c", "");
        assert_eq!(
            repository_of(&local.join("src")),
            local.display().to_string()
        );
        assert_eq!(repository_of(&t.path().join("nowhere")), "");
    }

    #[test]
    fn a_branch_gets_a_folder_beside_the_repository() {
        let t = tempfile::tempdir().unwrap();
        let t = fs::canonicalize(t.path()).unwrap();
        let main = t.join("shop");
        fs::create_dir_all(main.join("src")).unwrap();
        assert!(matches!(
            open_worktree(&main, "x"),
            Err(WorktreeError::NoRepository(_))
        ));
        for (f, text) in [
            ("src/a", "a"),
            (".gitignore", ".env\nbig\n"),
            (".worktreeinclude", ".env\nsrc/a\n"),
            (".env", "KEY=1"),
            ("big", "x"),
        ] {
            fs::write(main.join(f), text).unwrap();
        }
        let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
        git(&main, &["init", "-q"]).unwrap();
        git(&main, &["add", "."]).unwrap();
        git(&main, &[&who[..], &["commit", "-q", "-m", "x"]].concat()).unwrap();
        for bad in ["", "-f", "a b", "a..b"] {
            assert!(
                matches!(open_worktree(&main, bad), Err(WorktreeError::Name(_))),
                "{bad:?}"
            );
        }
        let w = open_worktree(&main.join("src"), "fix/tax").unwrap();
        assert_eq!(
            (w.at.clone(), w.known),
            (t.join("shop.worktrees/fix-tax"), false)
        );
        assert!(w.at.join("src/a").exists() && w.at.join(".env").exists());
        assert!(!w.at.join("big").exists());
        assert_eq!(main_repository(&w.at), main);
        assert_eq!(main_repository(&main), main);
        // A folder that only says so is none of its worktrees, nor is one that borrows the word of
        // a real one.
        let fake = t.join("fake");
        fs::create_dir(&fake).unwrap();
        for link in ["../shop/.git/worktrees/x", "../shop/.git/worktrees/fix-tax"] {
            fs::write(fake.join(".git"), format!("gitdir: {link}\n")).unwrap();
            assert_eq!(main_repository(&fake), fake, "{link}");
        }
        fs::remove_file(fake.join(".git")).unwrap();
        std::os::unix::fs::symlink(w.at.join(".git"), fake.join(".git")).unwrap();
        assert_eq!(main_repository(&fake), fake);
        // From inside it another one goes beside it, and the same name finds it again.
        assert!(open_worktree(&w.at, "fix/tax").unwrap().known);
        let other = open_worktree(&w.at, "other").unwrap();
        assert_eq!(other.at, t.join("shop.worktrees/other"));
        // A branch that is checked out can't be so twice, and Git says why.
        let now = git(&main, &["branch", "--show-current"]).unwrap();
        let e = open_worktree(&main, &now).unwrap_err().to_string();
        assert!(e.contains("can't be made: "), "{e}");
    }
}
