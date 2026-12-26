//! The files of a project, for a front end to pick from.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// Most files that are offered.
const MOST_LISTED: usize = 100_000;
/// Folders that hold nothing to pick in a project without Git.
const DULL: [&str; 4] = ["node_modules", "target", "__pycache__", "venv"];

/// The paths under `cwd`, without what Git ignores. Those that Git has come first, so that a heap of
/// new files, such as what a build left, doesn't take their place.
pub fn project_files(cwd: &Path) -> Vec<String> {
    let listed = Command::new("git")
        // The project's own settings may name a program for this to run.
        .args([
            "-c",
            "core.fsmonitor=false",
            "ls-files",
            "-z",
            "-t",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    if let Ok(o) = listed.as_ref()
        && o.status.success()
    {
        let all = String::from_utf8_lossy(&o.stdout);
        // With a slash at its end it is a repository of its own.
        let all = all.split('\0').filter_map(|l| l.split_once(' '));
        let all = all.filter(|(_, path)| !path.ends_with('/'));
        let (new, had): (Vec<_>, Vec<_>) = all.partition(|(tag, _)| *tag == "?");
        let mut out: Vec<_> = had.into_iter().chain(new).map(|(_, p)| p).collect();
        // One with a conflict is there up to three times.
        out.dedup();
        out.truncate(MOST_LISTED);
        return out.into_iter().map(str::to_owned).collect();
    }
    let mut out = Vec::new();
    walk(cwd, "", 0, &mut out);
    out
}

fn walk(cwd: &Path, within: &str, depth: usize, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(cwd.join(within)) else {
        return;
    };
    let mut names: Vec<_> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort_unstable();
    for name in names {
        if out.len() >= MOST_LISTED {
            return;
        }
        if name.starts_with('.') || DULL.contains(&name.as_str()) {
            continue;
        }
        let path = if within.is_empty() {
            name
        } else {
            format!("{within}/{name}")
        };
        match fs::symlink_metadata(cwd.join(&path)) {
            Ok(m) if m.is_dir() && depth < 8 => walk(cwd, &path, depth + 1, out),
            Ok(m) if !m.is_dir() => out.push(path),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn a_folder_without_git_is_listed_too() {
        let t = tempfile::tempdir().unwrap();
        for f in ["a.txt", "src/b.rs", "node_modules/x.js", ".hidden"] {
            let at = t.path().join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, "").unwrap();
        }
        assert_eq!(project_files(t.path()), ["a.txt", "src/b.rs"]);
    }

    #[test]
    fn what_git_has_comes_before_what_is_new() {
        let t = tempfile::tempdir().unwrap();
        let git = |args: &[&str], input: &str| {
            let mut c = Command::new("git");
            c.args(args).current_dir(t.path()).stdin(Stdio::piped());
            let mut c = c.stdout(Stdio::null()).spawn().unwrap();
            c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
            assert!(c.wait().unwrap().success(), "{args:?}");
        };
        git(&["init", "-q"], "");
        for f in ["src/a b.rs", "out/1", "out/2"] {
            let at = t.path().join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, "").unwrap();
        }
        git(&["add", "src"], "");
        let blob = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
        git(&["hash-object", "-w", "--stdin"], "");
        let both = [1, 2, 3].map(|n| format!("100644 {blob} {n}\tsrc/both\n"));
        git(&["update-index", "--index-info"], &both.concat());
        assert_eq!(
            project_files(t.path()),
            ["src/a b.rs", "src/both", "out/1", "out/2"]
        );
    }
}
