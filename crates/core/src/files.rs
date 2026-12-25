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

#[cfg(test)]
mod tests {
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
}
