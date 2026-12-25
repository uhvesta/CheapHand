//! The names that Git keeps in a repository's index: what it searches and lists.

use std::fs;
use std::path::{Path, PathBuf};

/// What an entry of the index is, by its mode.
const LINK: u32 = 0o120_000;
const FOLDER: u32 = 0o040_000;

/// A file that Git has, by its path from the top of the repository.
pub(super) struct Entry {
    pub name: String,
    pub link: bool,
}

/// The folder where Git keeps what belongs to the files in `project`. For a worktree or a module it
/// is somewhere else, and a file says where.
fn folder(project: &Path) -> Option<PathBuf> {
    let git = project.join(".git");
    if git.is_dir() {
        return Some(git);
    }
    let text = fs::read_to_string(&git).ok()?;
    Some(project.join(text.trim().strip_prefix("gitdir: ")?))
}

/// The files that Git has in `project`, or `None` if that can't be told.
pub(super) fn entries(project: &Path) -> Option<Vec<Entry>> {
    if !project.join(".git").exists() {
        return Some(Vec::new());
    }
    let dir = folder(project)?;
    let read = |name: &str| match fs::read(dir.join(name)) {
        Ok(b) => parse(&b, 20).or_else(|| parse(&b, 32)),
        // Nothing was added yet.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some((Vec::new(), None)),
        Err(_) => None,
    };
    let (mut all, shared) = read("index")?;
    // Most of a split index is in another file.
    if let Some(name) = shared {
        all.extend(read(&format!("sharedindex.{name}"))?.0);
    }
    Some(all)
}

/// The names of the files that Git has in `project`, or `None` if it has none or that can't be told.
pub(crate) fn tracked(project: &Path) -> Option<Vec<String>> {
    let all = entries(project)?.into_iter().map(|e| e.name);
    let all: Vec<_> = all.collect();
    (!all.is_empty()).then_some(all)
}

/// The entries of an index whose hashes have `hash` bytes, and the hash that names the shared part.
fn parse(b: &[u8], hash: usize) -> Option<(Vec<Entry>, Option<String>)> {
    let word = |at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let version = word(4)?;
    if b.get(..4)? != b"DIRC" || !(2..=4).contains(&version) {
        return None;
    }
    let (mut at, mut out) = (12, Vec::new());
    let mut name: Vec<u8> = Vec::new();
    for _ in 0..word(8)? {
        let start = at;
        let mode = word(at + 24)?;
        at += 40 + hash;
        let flags = u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?);
        at += if version > 2 && flags & 0x4000 != 0 {
            4
        } else {
            2
        };
        // The fourth version says how much of the name before is left out.
        let mut cut = name.len();
        if version == 4 {
            let mut c = *b.get(at)?;
            at += 1;
            cut = usize::from(c & 127);
            while c & 128 != 0 {
                c = *b.get(at)?;
                at += 1;
                cut = cut.checked_add(1)?.checked_mul(128)? + usize::from(c & 127);
            }
        }
        name.truncate(name.len().checked_sub(cut)?);
        let len = b.get(at..)?.iter().position(|c| *c == 0)?;
        name.extend(&b[at..at + len]);
        at += len + 1;
        if version < 4 {
            at = start + (at - start).next_multiple_of(8);
        }
        // This is also how a hash of another length shows.
        if usize::from(flags & 0xfff) != name.len().min(0xfff) || mode == FOLDER {
            return None;
        }
        out.push(Entry {
            name: String::from_utf8_lossy(&name).into_owned(),
            link: mode == LINK,
        });
    }
    let mut shared = None;
    while at + hash + 8 <= b.len() {
        let size = word(at + 4)? as usize;
        if &b[at..at + 4] == b"link" {
            let of = b.get(at + 8..at + 8 + hash)?;
            shared = Some(of.iter().map(|b| format!("{b:02x}")).collect());
        }
        at += 8 + size;
    }
    Some((out, shared))
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn every_kind_of_index_is_read() {
        for (kind, commands) in [
            ("", &[][..]),
            ("", &["update-index --index-version 4"]),
            ("", &["update-index --split-index", "add z"]),
            ("", &["add -N z"]),
            (
                "--object-format=sha256",
                &["update-index --index-version 4"],
            ),
        ] {
            let t = tempfile::tempdir().unwrap();
            let git = |s: &str| {
                let mut c = Command::new("git");
                c.current_dir(t.path()).args(s.split_whitespace());
                c.env("GIT_CONFIG_GLOBAL", "/dev/null");
                assert!(c.output().unwrap().status.success(), "{s}");
            };
            git(&format!("init -q {kind}"));
            assert!(entries(t.path()).unwrap().is_empty());
            fs::create_dir(t.path().join("src")).unwrap();
            for f in ["a", ".env", "src/lib.rs", "src/long.name.rs"] {
                fs::write(t.path().join(f), "").unwrap();
            }
            std::os::unix::fs::symlink("a", t.path().join("l")).unwrap();
            git("add -A");
            fs::write(t.path().join("z"), "").unwrap();
            commands.iter().for_each(|c| git(c));
            let mut all = entries(t.path()).unwrap();
            // One without a name stands for a change of another.
            all.retain(|e| !matches!(e.name.as_str(), "" | "z"));
            assert!(all.iter().all(|e| e.link == (e.name == "l")));
            let names: Vec<_> = all.iter().map(|e| e.name.as_str()).collect();
            let all = [".env", "a", "l", "src/lib.rs", "src/long.name.rs"];
            assert_eq!(names, all, "{kind} {commands:?}");
        }
        assert!(parse(b"DIRC\0\0\0\x09", 20).is_none());
    }
}
