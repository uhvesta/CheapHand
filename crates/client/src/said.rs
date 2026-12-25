//! The messages that were sent from a folder, kept in a file so that later sessions have them.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How long the file may get before the old half goes, in bytes.
const MOST: u64 = 512 << 10;

/// A message with more bytes, such as one that a long text was pasted into, has a file of its own,
/// so that the others stay. That many of them are kept for all folders.
const LONG: usize = 64 << 10;
const FILES: usize = 20;

/// The message history of one folder.
#[derive(Debug, Clone)]
pub struct Said {
    at: PathBuf,
}

/// A message, or the name of the file that it is in.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Entry {
    Text(String),
    File { file: String },
}

/// A name for the folder that is the same every time (FNV-1a).
fn name_of(cwd: &str) -> String {
    format!("{:016x}.jsonl", hash_of(cwd))
}

fn hash_of(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The files of long messages.
fn long(at: &Path) -> PathBuf {
    at.with_file_name("long")
}

impl Said {
    /// The history of a folder, and what is in it, the oldest message first.
    pub fn open(home: &Path, cwd: &str) -> (Self, Vec<String>) {
        let at = home.join("history").join(name_of(cwd));
        let text = fs::read_to_string(&at).unwrap_or_default();
        let all = text
            .lines()
            .filter_map(|l| match serde_json::from_str(l).ok()? {
                Entry::Text(t) => Some(t),
                // It is a name and no path.
                Entry::File { file } => {
                    let name = Path::new(&file).file_name()?;
                    fs::read_to_string(long(&at).join(name)).ok()
                }
            });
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
        let entry = if text.len() > LONG {
            Entry::File {
                file: self.put_long(text)?,
            }
        } else {
            Entry::Text(text.to_owned())
        };
        let mut f = OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.at)?;
        f.write_all(format!("{}\n", serde_json::to_string(&entry)?).as_bytes())
    }

    /// Writes a long message into a file, whose name comes back, and takes the oldest ones away.
    fn put_long(&self, text: &str) -> io::Result<String> {
        let dir = long(&self.at);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        let name = format!("{:016x}.txt", hash_of(text));
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(dir.join(&name))?;
        f.write_all(text.as_bytes())?;
        let mut all: Vec<_> = fs::read_dir(&dir)?
            .filter_map(|e| {
                let e = e.ok()?;
                Some((e.metadata().ok()?.modified().ok()?, e.path()))
            })
            .collect();
        all.sort();
        for (_, old) in all.iter().rev().skip(FILES) {
            let _ = fs::remove_file(old);
        }
        Ok(name)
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
    fn a_long_message_leaves_the_others_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = Said::open(dir.path(), "/w");
        let long = "a line of a log\n".repeat(300_000);
        for i in 0..30 {
            s.add(&format!("short {i}")).unwrap();
            s.add(&format!("{long}{i}")).unwrap();
        }
        assert!(fs::metadata(&s.at).unwrap().len() < 10_000);
        let (_, h) = Said::open(dir.path(), "/w");
        assert_eq!(h.iter().filter(|t| t.starts_with("short")).count(), 30);
        assert_eq!(h.len(), 30 + FILES);
        assert_eq!(h.last(), Some(&format!("{long}29")));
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
