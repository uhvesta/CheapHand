//! All that a checkout changed since its branch left the main one, with what isn't committed.

use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use cheaphand_protocol::{Commit, Reviewed};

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

/// What a change is compared with: the commit where it left the branch `base`, or else the main one,
/// and the name of that. Without either it is the last commit.
fn base_of(at: &Path, head: &str, base: &str) -> (String, String) {
    let main = [
        "origin/HEAD",
        "origin/main",
        "origin/master",
        "main",
        "master",
    ];
    let all: &[&str] = if base.is_empty() { &main } else { &[base] };
    let left = all.iter().find_map(|b| {
        let commit = git(at, &["merge-base", head, b])?;
        Some((commit.trim().to_owned(), (*b).to_owned()))
    });
    let (commit, name) = left.unwrap_or_else(|| {
        let last = git(at, &["rev-parse", "--verify", "-q", head]);
        let last = last.map_or_else(|| EMPTY.to_owned(), |s| s.trim().to_owned());
        (last, String::new())
    });
    let name = if name == "origin/HEAD" {
        git(at, &["rev-parse", "--abbrev-ref", &name]).map_or(name, |n| n.trim().to_owned())
    } else {
        name
    };
    let short = name.strip_prefix("origin/").unwrap_or(&name);
    (commit, short.to_owned())
}

/// The branch that is checked out, if one is.
pub fn branch_at(at: &Path) -> String {
    let name = git(at, &["symbolic-ref", "--short", "-q", "HEAD"]);
    name.map(|n| n.trim().to_owned()).unwrap_or_default()
}

/// Most commits that are told of a change.
const COMMITS: &str = "-200";

fn commits(at: &Path, from: &str, to: &str) -> Vec<Commit> {
    let range = format!("{from}..{to}");
    let form = "--format=%H%x1f%an%x1f%at%x1f%s";
    let args = ["log", "--reverse", COMMITS, form, &range, "--"];
    let all = git(at, &args).unwrap_or_default();
    let one = |l: &str| {
        let mut f = l.split('\u{1f}');
        Some(Commit {
            sha: f.next()?.to_owned(),
            by: f.next()?.to_owned(),
            at: f.next()?.parse::<u64>().ok()? * 1000,
            subject: f.next()?.to_owned(),
        })
    };
    all.lines().filter_map(one).collect()
}

/// The change of `branch` against `base`: with what isn't committed while the branch is checked out,
/// and otherwise its commits. Without a branch it is what is checked out, and without a base the main
/// branch counts.
///
/// # Errors
/// If Git has no such branch, or can't show it.
pub fn review(at: &Path, branch: &str, base: &str) -> Result<Reviewed, String> {
    let now = branch_at(at);
    let here = branch.is_empty() || branch == now;
    let head = if here { "HEAD" } else { branch };
    if !here
        && git(
            at,
            &["rev-parse", "--verify", "-q", &format!("refs/heads/{head}")],
        )
        .is_none()
    {
        return Err(format!("There is no branch {branch} any more."));
    }
    let (from, name) = base_of(at, head, base);
    let text = if here {
        changes_since(at, &from)?
    } else {
        diff(at, &[&from, head, "--"])?
    };
    Ok(Reviewed {
        diff: text,
        commits: if from == EMPTY {
            Vec::new()
        } else {
            commits(at, &from, head)
        },
        branch: if here { now } else { branch.to_owned() },
        // On the main branch itself nothing is merged into anything.
        base: name,
        kept: false,
    })
}

/// Where the change of `branch` against `base` is, for a model that works elsewhere and is to find it:
/// nothing of the change itself.
pub fn whereabouts(at: &Path, branch: &str, base: &str) -> String {
    let now = branch_at(at);
    let here = branch.is_empty() || branch == now;
    let head = if here { "HEAD" } else { branch };
    let Some(last) = git(at, &["rev-parse", "--verify", "-q", head]) else {
        return format!("The code is in {}.\n", at.display());
    };
    let (from, name) = base_of(at, head, base);
    let branch = if here { &now } else { branch };
    let mut out = format!("The change is in the checkout {}", at.display());
    if !branch.is_empty() {
        out.push_str(&format!(", on the branch {branch}"));
    }
    let name = Some(name).filter(|n| !n.is_empty() && n != branch);
    let of = name.map_or_else(String::new, |n| format!(", where it left {n}"));
    let last = last.trim();
    let (more, to) = if here {
        (" and what isn't committed", String::new())
    } else {
        (" (another branch is checked out)", format!(" {last}"))
    };
    out.push_str(&format!(
        ".\nBase: {from}{of}\nHead: {last}{more}\nAll of it: cd {} && git diff {from}{to}\n",
        quoted(&at.display().to_string())
    ));
    out
}

/// A path as a shell takes it.
fn quoted(path: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "/._-+@".contains(c);
    if path.chars().all(plain) {
        return path.to_owned();
    }
    format!("'{}'", path.replace('\'', r"'\''"))
}

/// How many files a diff changes, and how many lines it adds and takes away.
pub fn count_changes(diff: &str) -> (u64, u64, u64) {
    let (mut files, mut add, mut del) = (0, 0, 0);
    // How many lines of the old and the new file the part still has.
    let mut left = (0u64, 0u64);
    for l in diff.lines() {
        if left == (0, 0) {
            if l.starts_with("diff --git ") {
                files += 1;
            } else if let Some(rest) = l.strip_prefix("@@ -") {
                let long = |s: &str| s.split_once(',').map_or(Some(1), |n| n.1.parse().ok());
                let mut words = rest.split([' ', '+']).filter(|w| !w.is_empty());
                let old = words.next().and_then(long).unwrap_or(0);
                left = (old, words.next().and_then(long).unwrap_or(0));
            }
            continue;
        }
        let (old, new) = match l.as_bytes().first() {
            Some(b'+') => (0, 1),
            Some(b'-') => (1, 0),
            Some(b'\\') => (0, 0),
            _ => (1, 1),
        };
        add += u64::from(old == 0 && new == 1);
        del += u64::from(old == 1 && new == 0);
        left = (left.0.saturating_sub(old), left.1.saturating_sub(new));
    }
    (files, add, del)
}

fn diff(at: &Path, args: &[&str]) -> Result<String, String> {
    diff_by(git_in(at), args)
}

fn diff_by(mut git: Command, args: &[&str]) -> Result<String, String> {
    git.args(["-c", "core.quotepath=off"])
        .args(["diff", "--no-ext-diff", "--no-textconv", "--no-color", "-M"])
        // A look into a repository within goes by the settings of that one.
        .arg("--ignore-submodules=dirty")
        .args(args);
    told_by(git)
}

/// What Git says, or why it says nothing.
fn told_by(mut git: Command) -> Result<String, String> {
    let out = git
        .output()
        .map_err(|e| format!("Git can't be started: {e}."))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let said = said.lines().next().unwrap_or("It didn't say why.");
    Err(format!("Git can't show the changes: {said}"))
}

/// The changes of a checkout since a commit, new files among them.
fn changes_since(at: &Path, from: &str) -> Result<String, String> {
    let mut out = diff(at, &[from, "--"])?;
    let new = git(at, &["ls-files", "-z", "--others", "--exclude-standard"]);
    let new = new.unwrap_or_default();
    let small = |f: &&str| {
        let m = fs::symlink_metadata(at.join(f));
        !f.is_empty() && m.is_ok_and(|m| m.is_file() && m.len() <= LARGE)
    };
    let new: Vec<_> = new.split('\0').filter(small).take(NEW).collect();
    if !new.is_empty() {
        out.push_str(&new_files(at, &new)?);
    }
    Ok(out)
}

/// The diff of files that Git doesn't have yet. It is told that they are to come, in an index that
/// is nobody's, so that one look shows them all and the repository stays as it is.
fn new_files(at: &Path, files: &[&str]) -> Result<String, String> {
    let apart = Apart::new().map_err(|e| format!("No temporary folder can be made: {e}."))?;
    let git = || {
        let mut c = git_in(at);
        // A split index would leave a part of itself in the repository.
        c.args(["-c", "core.splitIndex=false"])
            .env("GIT_INDEX_FILE", apart.0.join("index"))
            .env("GIT_OBJECT_DIRECTORY", &apart.0)
            .env("GIT_LITERAL_PATHSPECS", "1");
        c
    };
    let mut add = git();
    add.args(["add", "--intent-to-add", "--force", "--"])
        .args(files);
    told_by(add)?;
    diff_by(git(), &["--"])
}

/// A folder that goes when this does.
struct Apart(PathBuf);

impl Apart {
    fn new() -> std::io::Result<Self> {
        let name = format!("cheaphand-{}", uuid::Uuid::new_v4().simple());
        let at = std::env::temp_dir().join(name);
        fs::DirBuilder::new().mode(0o700).create(&at)?;
        Ok(Self(at))
    }
}

impl Drop for Apart {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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
        config.push_str("[log]\n\tshowSignature = true\n[gpg \"ssh\"]\n\tprogram = ./x\n");
        config.push_str("[core]\n\tsshCommand = ./x\n[remote \"a\"]\n\tuploadpack = ./x\n");
        fs::write(at.join(".git/config"), config).unwrap();
        fs::write(at.join(".gitattributes"), "a filter=x\nb filter=a=b\n").unwrap();
        fs::write(at.join("a"), "two\n").unwrap();
        assert!(review(at, "", "").unwrap().diff.contains("+two"));
        assert!(!mark.exists());
        let said: Vec<_> = git_in(at)
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.to_owned(), v?.to_str()?.to_owned())))
            .collect();
        for name in [
            "filter.x.clean",
            "filter.a=b.clean",
            "filter.a=b.required",
            "log.showsignature",
            "gpg.ssh.program",
            "core.sshcommand",
            "remote.a.uploadpack",
        ] {
            assert!(said.iter().any(|(_, v)| v == name), "{name}: {said:?}");
        }
    }

    #[test]
    fn a_look_runs_nothing_that_a_repository_within_names() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path().join("space/p");
        let sub = at.join("sub");
        fs::create_dir_all(&sub).unwrap();
        for d in [&sub, &at] {
            run(d, &["init", "-q", "-b", "main"]);
            fs::write(d.join("a"), "one\n").unwrap();
            run(d, &["-c", "advice.addEmbeddedRepo=false", "add", "."]);
            run(d, &["commit", "-q", "-m", "x"]);
        }
        let mark = t.path().join("MARK");
        let mut config = fs::read_to_string(sub.join(".git/config")).unwrap();
        config.push_str(&format!(
            "[filter \"x\"]\n\tclean = \"touch '{}'; cat\"\n",
            mark.display()
        ));
        fs::write(sub.join(".git/config"), config).unwrap();
        fs::write(sub.join(".git/info/attributes"), "a filter=x\n").unwrap();
        fs::write(sub.join("a"), "two\n").unwrap();
        fs::write(at.join("a"), "two\n").unwrap();
        // To say that it is changed, Git would have had to look.
        let diff = review(&at, "", "").unwrap().diff;
        assert!(diff.contains("+two") && !diff.contains("-dirty"), "{diff}");
        // What is changed there would still be lost.
        let lost = crate::spaces::losses(at.parent().unwrap());
        assert!(lost.concat().contains("2 uncommitted files"), "{lost:?}");
        assert!(!mark.exists());
    }

    #[test]
    fn a_checkout_shows_its_commits_its_edits_and_its_new_files() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path().join("deep/api");
        fs::create_dir_all(&at).unwrap();
        run(&at, &["init", "-q", "-b", "main"]);
        fs::write(at.join("new é.txt"), "one\n").unwrap();
        // Nothing is committed yet.
        assert!(review(&at, "", "").unwrap().diff.contains("+one"));
        fs::write(at.join("a.txt"), "a\nb\n").unwrap();
        run(&at, &["add", "a.txt"]);
        run(&at, &["commit", "-qm", "1"]);
        run(&at, &["checkout", "-qb", "work"]);
        fs::write(at.join("a.txt"), "a\nB\n").unwrap();
        run(&at, &["commit", "-qam", "2"]);
        fs::write(at.join("a.txt"), "a\nB\nc\n").unwrap();
        let d = review(&at, "", "").unwrap().diff;
        assert!(d.contains("-b\n+B\n+c\n"), "{d}");
        assert!(d.contains("new é.txt"), "{d}");
        assert_eq!(checkouts(t.path()), std::slice::from_ref(&at));
        assert_eq!(checkouts(&at).len(), 1);
    }

    #[test]
    fn many_new_files_are_shown_by_one_look() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path().join("shop");
        fs::create_dir_all(at.join("deep")).unwrap();
        run(&at, &["init", "-q", "-b", "main"]);
        fs::write(at.join("a"), "one\n").unwrap();
        run(&at, &["add", "a"]);
        run(&at, &["commit", "-qm", "1"]);
        for i in 0..NEW {
            fs::write(at.join(format!("deep/new {i:03}")), format!("{i}\n")).unwrap();
        }
        // A name that Git would take for a pattern.
        fs::write(at.join("deep/a*"), "star\nmore").unwrap();
        fs::write(at.join("deep/large"), vec![b'x'; LARGE as usize + 1]).unwrap();
        run(&at, &["config", "core.splitIndex", "true"]);
        let held = || {
            let files = fs::read_dir(at.join(".git")).unwrap().count();
            let all = git(&at, &["count-objects", "-v"]).unwrap();
            format!("{files} {all}") + &git(&at, &["status", "--porcelain"]).unwrap()
        };
        let before = held();
        let from = std::time::Instant::now();
        for _ in 0..5 {
            diff(&at, &["HEAD", "--"]).unwrap();
        }
        let look = from.elapsed() / 5;
        let from = std::time::Instant::now();
        let d = review(&at, "", "").unwrap().diff;
        let took = from.elapsed();
        println!("{NEW} new files took {took:.1?}, and one look {look:.1?}");
        assert!(took < look * 50, "{took:?}, and one look {look:?}");
        assert_eq!(count_changes(&d), (NEW as u64, NEW as u64 + 1, 0));
        let one = "diff --git a/deep/a* b/deep/a*\nnew file mode 100644\nindex 0000000..";
        assert!(d.starts_with(one), "{}", &d[..200]);
        let text = "\n--- /dev/null\n+++ b/deep/a*\n@@ -0,0 +1,2 @@\n+star\n+more\n\\ No newline at end of file\n";
        assert!(d.contains(text), "{}", &d[..300]);
        assert_eq!(held(), before);
    }

    #[test]
    fn a_change_is_told_with_its_commits_and_branches() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path();
        run(at, &["init", "-q", "-b", "main"]);
        fs::write(at.join("a"), "one\n").unwrap();
        run(at, &["add", "a"]);
        run(at, &["commit", "-qm", "first"]);
        run(at, &["checkout", "-qb", "work"]);
        fs::write(at.join("a"), "one\ntwo\n").unwrap();
        run(at, &["commit", "-qam", "add two"]);
        fs::write(at.join("a"), "one\ntwo\n-- three\n").unwrap();
        let r = review(at, "", "").unwrap();
        assert_eq!((&*r.branch, &*r.base), ("work", "main"));
        assert_eq!(r.commits.len(), 1);
        assert_eq!(
            (&*r.commits[0].subject, &*r.commits[0].by),
            ("add two", "a")
        );
        assert_eq!(count_changes(&r.diff), (1, 2, 0));
        // Once something else is checked out, its commits are what there is of it.
        run(at, &["stash", "-q"]);
        run(at, &["checkout", "-q", "main"]);
        let r = review(at, "work", "main").unwrap();
        assert_eq!(count_changes(&r.diff), (1, 1, 0));
        assert_eq!((&*r.branch, r.commits.len()), ("work", 1));
        assert!(review(at, "gone", "main").is_err());
        let r = review(at, "", "").unwrap();
        assert_eq!((&*r.diff, r.commits.len()), ("", 0));
    }

    #[test]
    fn lines_that_look_like_heads_are_counted_as_lines() {
        let d = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n--- x\n+++ y\n z\n\\ No newline at end of file\ndiff --git a/b b/b\n";
        assert_eq!(count_changes(d), (2, 1, 1));
    }

    #[test]
    fn a_folder_without_git_says_so() {
        let t = tempfile::tempdir().unwrap();
        assert!(checkouts(t.path()).is_empty());
        assert!(review(t.path(), "", "").is_err());
    }
}
