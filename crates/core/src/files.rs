//! The files of a project, for a front end to pick from.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// Most files that are offered.
const MOST_LISTED: usize = 20_000;
/// Folders that hold nothing to pick in a project without Git.
const DULL: [&str; 4] = ["node_modules", "target", "__pycache__", "venv"];

/// The paths under `cwd`, without what Git ignores.
pub fn project_files(cwd: &Path) -> Vec<String> {
    let listed = Command::new("git")
        // The project's own settings may name a program for this to run.
        .args([
            "-c",
            "core.fsmonitor=false",
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--deduplicate",
        ])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    if let Ok(o) = listed.as_ref()
        && o.status.success()
    {
        let all = String::from_utf8_lossy(&o.stdout);
        return all
            .split('\0')
            .filter(|p| !p.is_empty() && !p.ends_with('/'))
            .take(MOST_LISTED)
            .map(str::to_owned)
            .collect();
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

/// The paths that go with what was typed, the best first: the name begins with it, holds it, the
/// path holds it, or its letters come in that order.
pub fn match_files<'a>(files: &'a [String], typed: &str, most: usize) -> Vec<&'a str> {
    let want = typed.to_lowercase();
    let rank = |f: &'a String| {
        let path = f.to_lowercase();
        let name = path.rsplit('/').next().unwrap_or_default();
        let r = if name.starts_with(&want) {
            0
        } else if name.contains(&want) {
            1
        } else if path.contains(&want) {
            2
        } else if in_order(&path, &want) {
            3
        } else {
            return None;
        };
        Some(((r, f.len()), f.as_str()))
    };
    let mut found: Vec<_> = files.iter().filter_map(rank).collect();
    found.sort_by_key(|x| x.0);
    found.into_iter().take(most).map(|x| x.1).collect()
}

/// Whether the letters of `want` come in `s` one after the other.
fn in_order(s: &str, want: &str) -> bool {
    let mut left = s.chars();
    want.chars().all(|w| left.any(|c| c == w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_found_by_name_then_by_path_then_by_letters() {
        let files = [
            "src/cart.py",
            "docs/art.md",
            "art/readme.md",
            "src/a/really/thing.py",
            "README.md",
        ]
        .map(str::to_owned);
        assert_eq!(
            match_files(&files, "art", 9),
            [
                "docs/art.md",
                "src/cart.py",
                "art/readme.md",
                "src/a/really/thing.py"
            ]
        );
        assert_eq!(
            match_files(&files, "READ", 9),
            ["README.md", "art/readme.md"]
        );
        assert_eq!(match_files(&files, "", 2), ["README.md", "src/cart.py"]);
        assert!(match_files(&files, "zz", 9).is_empty());
    }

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
}
