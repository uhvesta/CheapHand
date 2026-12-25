//! Pasted texts that are too long for a message. Each lies in a file of the session's folder,
//! `pastes/NAME.txt`, and the message has its beginning and says where the rest is. Whoever looks
//! at the conversation gets all of it.

use std::borrow::Cow;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use super::Core;
use crate::text::{change_pastes, has_pastes, paste_block, paste_in_file};

/// A text with more characters goes into a file.
const LONG: usize = 40_000;
/// What the message has of it then, in lines and in bytes.
const LINES: usize = 40;
const BYTES: usize = 4_000;

fn write(dir: &Path, name: &str, text: &str) -> io::Result<PathBuf> {
    let path = dir.join(name);
    if fs::metadata(&path).is_ok_and(|m| m.len() == text.len() as u64) {
        return Ok(path);
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let new = dir.join(format!("{name}.new"));
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?;
    f.write_all(text.as_bytes())?;
    fs::rename(new, &path)?;
    Ok(path)
}

impl Core {
    fn pastes(&self) -> PathBuf {
        self.context_path().with_file_name("pastes")
    }

    /// A message with the texts that are too long for it put into files.
    pub(super) fn put_down<'a>(&self, message: &'a str) -> Cow<'a, str> {
        if message.len() <= LONG || !has_pastes(message) {
            return Cow::Borrowed(message);
        }
        let dir = self.pastes();
        Cow::Owned(change_pastes(message, |p| {
            if p.file.is_some() || p.text.chars().count() <= LONG {
                return None;
            }
            let sum = Sha256::digest(p.text.as_bytes());
            let name: String = sum[..6].iter().map(|b| format!("{b:02x}")).collect();
            // Where it can't be written, the model gets it as it is.
            let path = write(&dir, &format!("{name}.txt"), p.text).ok()?;
            let begins = match p.text.match_indices('\n').nth(LINES - 1) {
                Some((at, _)) => &p.text[..at],
                None => p.text,
            };
            let begins = &begins[..begins.floor_char_boundary(BYTES)];
            Some(paste_in_file(p.text, begins, &path.display().to_string()))
        }))
    }

    /// The message with all of these texts in it again.
    pub(super) fn picked_up(&self, message: &str) -> String {
        if !message.contains("\" all-in=\"") {
            return message.to_owned();
        }
        let dir = self.pastes();
        change_pastes(message, |p| {
            // A copy of the session has its own.
            let name = Path::new(p.file?).file_name()?;
            fs::read_to_string(dir.join(name))
                .ok()
                .map(|t| paste_block(&t))
        })
    }
}
