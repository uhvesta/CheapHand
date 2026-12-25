//! The machines that `ssh` knows by a name, from the user's own files. They are only read.

use std::fs;
use std::path::{Path, PathBuf};

/// How deep one file may take in others.
const DEEPEST: usize = 8;

/// The names in `~/.ssh/config` and in the files that it takes in, as they come, without patterns.
pub fn ssh_names(user_home: &Path) -> Vec<String> {
    let ssh = user_home.join(".ssh");
    let mut out = Vec::new();
    read(&ssh, &ssh.join("config"), 0, &mut out);
    out
}

fn read(ssh: &Path, at: &Path, depth: usize, out: &mut Vec<String>) {
    let Ok(text) = fs::read_to_string(at) else {
        return;
    };
    for line in text.lines() {
        let line = line.trim();
        // The word may stand before `=`.
        let end = line.find(|c: char| c.is_whitespace() || c == '=');
        let Some((word, rest)) = end.map(|i| line.split_at(i)) else {
            continue;
        };
        let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
        let words = rest.split_whitespace().map(|w| w.trim_matches('"'));
        if word.eq_ignore_ascii_case("host") {
            for w in words {
                let pattern = w.contains(['*', '?', '!']) || w.starts_with('-');
                if !w.is_empty() && !pattern && !out.iter().any(|o| o == w) {
                    out.push(w.to_owned());
                }
            }
        } else if word.eq_ignore_ascii_case("include") && depth < DEEPEST {
            for w in words {
                for f in files(ssh, w) {
                    read(ssh, &f, depth + 1, out);
                }
            }
        }
    }
}

/// The files that a word of `Include` means. Stars are only understood in the last part.
fn files(ssh: &Path, word: &str) -> Vec<PathBuf> {
    let at = match word.strip_prefix("~/") {
        Some(rest) => ssh.parent().unwrap_or(ssh).join(rest),
        None => ssh.join(word),
    };
    let name = at.file_name().unwrap_or_default().to_string_lossy();
    let Some((before, after)) = name.split_once('*') else {
        return vec![at];
    };
    let all = at.parent().and_then(|d| fs::read_dir(d).ok());
    let mut out: Vec<_> = all
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            let n = p.file_name().unwrap_or_default().to_string_lossy();
            n.len() >= before.len() + after.len()
                && n.starts_with(before)
                && n.ends_with(after)
                && (!before.is_empty() || !n.starts_with('.'))
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_from_the_users_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(ssh_names(dir.path()).is_empty());
        let ssh = dir.path().join(".ssh");
        fs::create_dir_all(ssh.join("more")).unwrap();
        fs::write(
            ssh.join("config"),
            "Include more/*.conf\n# Host no\nHost box gpu *.corp !bad\n  HostName 10.0.0.1\nhost=studio\nHost box\nHost *\n",
        )
        .unwrap();
        // One that takes itself in ends all the same.
        fs::write(ssh.join("more/a.conf"), "Host work\nInclude config\n").unwrap();
        fs::write(ssh.join("more/a.txt"), "Host not\n").unwrap();
        assert_eq!(ssh_names(dir.path()), ["work", "box", "gpu", "studio"]);
    }
}
