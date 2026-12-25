//! All that a checkout changed since its branch left the main one, with what isn't committed.

use std::fs;
use std::path::{Path, PathBuf};

use crate::spaces::{git, git_in};

/// How deep below a folder checkouts are looked for, and how many are told.
const DEEP: usize = 3;
const MOST: usize = 20;

/// The most new files that are shown, and the largest of them.
const NEW: usize = 200;
const LARGE: u64 = 1 << 20;

/// The tree without anything in it, which every repository knows.
const EMPTY: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The checkout that a folder is in, or those below it.
pub fn checkouts(at: &Path) -> Vec<PathBuf> {
    if let Some(top) = git(at, &["rev-parse", "--show-toplevel"]) {
        return vec![PathBuf::from(top.trim_end())];
    }
    let mut out = Vec::new();
    look(at, DEEP, &mut out);
    out
}

fn look(at: &Path, deep: usize, out: &mut Vec<PathBuf>) {
    let mut dirs: Vec<PathBuf> = fs::read_dir(at)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            !name.starts_with('.') && name != "node_modules" && name != "target"
        })
        .map(|e| e.path())
        .collect();
    dirs.sort();
    for d in dirs {
        if out.len() == MOST {
            return;
        }
        if d.join(".git").exists() {
            out.push(d);
        } else if deep > 1 {
            look(&d, deep - 1, out);
        }
    }
}

/// What a checkout is compared with: where it left the main branch, or its last commit.
fn base(at: &Path) -> String {
    let main = [
        "origin/HEAD",
        "origin/main",
        "origin/master",
        "main",
        "master",
    ];
    main.iter()
        .find_map(|b| git(at, &["merge-base", "HEAD", b]))
        .or_else(|| git(at, &["rev-parse", "--verify", "-q", "HEAD"]))
        .map_or_else(|| EMPTY.to_owned(), |s| s.trim().to_owned())
}

/// Runs `git diff`, which says with 1 that there are differences where no repository is asked.
fn diff(at: &Path, args: &[&str]) -> Result<String, String> {
    let out = git_in(at)
        .args(["-c", "core.quotepath=off"])
        .args(["diff", "--no-ext-diff", "--no-textconv", "--no-color", "-M"])
        .args(args)
        .output()
        .map_err(|e| format!("Git can't be started: {e}."))?;
    if matches!(out.status.code(), Some(0 | 1)) {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let said = said.lines().next().unwrap_or("It didn't say why.");
    Err(format!("Git can't show the changes: {said}"))
}

/// The changes of a checkout, new files among them.
pub fn checkout_diff(at: &Path) -> Result<String, String> {
    let mut out = diff(at, &[&base(at), "--"])?;
    let new = git(at, &["ls-files", "-z", "--others", "--exclude-standard"]);
    let new = new.unwrap_or_default();
    let small = |f: &&str| {
        let m = fs::symlink_metadata(at.join(f));
        !f.is_empty() && m.is_ok_and(|m| m.is_file() && m.len() <= LARGE)
    };
    for f in new.split('\0').filter(small).take(NEW) {
        out.push_str(&diff(at, &["--no-index", "--", "/dev/null", f])?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};

    use super::*;

    fn run(at: &Path, args: &[&str]) {
        let who = ["-c", "user.name=a", "-c", "user.email=a@b"];
        let ok = Command::new("git")
            .arg("-C")
            .arg(at)
            .args(who)
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn a_look_runs_nothing_that_the_repository_names() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path();
        run(at, &["init", "-q", "-b", "main"]);
        fs::write(at.join("a"), "one\n").unwrap();
        run(at, &["add", "a"]);
        run(at, &["commit", "-q", "-m", "x"]);
        let mark = t.path().join("MARK");
        let mut config = fs::read_to_string(at.join(".git/config")).unwrap();
        for name in ["x", "a=b"] {
            config.push_str(&format!(
                "[filter \"{name}\"]\n\tclean = \"touch '{}'; cat\"\n\trequired = true\n",
                mark.display()
            ));
        }
        fs::write(at.join(".git/config"), config).unwrap();
        fs::write(at.join(".gitattributes"), "a filter=x\nb filter=a=b\n").unwrap();
        fs::write(at.join("a"), "two\n").unwrap();
        assert!(checkout_diff(at).unwrap().contains("+two"));
        assert!(!mark.exists());
        let said: Vec<_> = git_in(at)
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.to_owned(), v?.to_str()?.to_owned())))
            .collect();
        for name in ["filter.x.clean", "filter.a=b.clean", "filter.a=b.required"] {
            assert!(said.iter().any(|(_, v)| v == name), "{name}: {said:?}");
        }
    }

    #[test]
    fn a_checkout_shows_its_commits_its_edits_and_its_new_files() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path().join("deep/api");
        fs::create_dir_all(&at).unwrap();
        run(&at, &["init", "-q", "-b", "main"]);
        fs::write(at.join("new é.txt"), "one\n").unwrap();
        // Nothing is committed yet.
        assert!(checkout_diff(&at).unwrap().contains("+one"));
        fs::write(at.join("a.txt"), "a\nb\n").unwrap();
        run(&at, &["add", "a.txt"]);
        run(&at, &["commit", "-qm", "1"]);
        run(&at, &["checkout", "-qb", "work"]);
        fs::write(at.join("a.txt"), "a\nB\n").unwrap();
        run(&at, &["commit", "-qam", "2"]);
        fs::write(at.join("a.txt"), "a\nB\nc\n").unwrap();
        let d = checkout_diff(&at).unwrap();
        assert!(d.contains("-b\n+B\n+c\n"), "{d}");
        assert!(d.contains("new é.txt"), "{d}");
        assert_eq!(checkouts(t.path()), std::slice::from_ref(&at));
        assert_eq!(checkouts(&at).len(), 1);
    }

    #[test]
    fn a_folder_without_git_says_so() {
        let t = tempfile::tempdir().unwrap();
        assert!(checkouts(t.path()).is_empty());
        assert!(checkout_diff(t.path()).is_err());
    }
}
