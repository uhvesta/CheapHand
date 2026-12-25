//! The messages that were sent from a folder, kept in a file so that later sessions have them.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// How long the file may get before the old half goes, in bytes.
const MOST: u64 = 512 << 10;

/// The message history of one folder.
#[derive(Debug, Clone)]
pub struct Said {
    at: PathBuf,
}

/// A name for the folder that is the same every time (FNV-1a).
fn name_of(cwd: &str) -> String {
    let hash = cwd.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}.jsonl")
}

impl Said {
    /// The history of a folder, and what is in it, the oldest message first.
    pub fn open(home: &Path, cwd: &str) -> (Self, Vec<String>) {
        let at = home.join("history").join(name_of(cwd));
        let text = fs::read_to_string(&at).unwrap_or_default();
        let all = text.lines().filter_map(|l| serde_json::from_str(l).ok());
        let all = all.collect();
        (Self { at }, all)
    }

    /// Adds a message.
    pub fn add(&self, text: &str) -> io::Result<()> {
        if let Some(dir) = self.at.parent() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        if fs::metadata(&self.at).is_ok_and(|m| m.len() > MOST) {
            let all = fs::read_to_string(&self.at)?;
            let half = all[all.ceil_char_boundary(all.len() / 2)..].split_once('\n');
            fs::write(&self.at, half.map_or("", |h| h.1))?;
        }
        let mut f = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.at)?;
        f.write_all(format!("{}\n", serde_json::Value::from(text)).as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_there_again() {
        let dir = tempfile::tempdir().unwrap();
        let (s, h) = Said::open(dir.path(), "/w");
        assert!(h.is_empty());
        for t in ["one", "two\nlines"] {
            s.add(t).unwrap();
        }
        let (_, h) = Said::open(dir.path(), "/w");
        assert_eq!(h, ["one", "two\nlines"]);
        let (_, h) = Said::open(dir.path(), "/other");
        assert!(h.is_empty());
    }

    #[test]
    fn the_file_doesnt_grow_for_ever() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = Said::open(dir.path(), "/w");
        let long = "é".repeat(20_000);
        for _ in 0..40 {
            s.add(&long).unwrap();
        }
        assert!(fs::metadata(&s.at).unwrap().len() < MOST + 50_000);
        let (_, h) = Said::open(dir.path(), "/w");
        assert_eq!(h.last(), Some(&long));
    }
}
