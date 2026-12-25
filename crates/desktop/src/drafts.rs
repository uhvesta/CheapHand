//! What was written and not sent, which outlives the window: the message box of each session, and
//! comments on lines of a diff.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Most of either that are kept; the oldest go first.
const MOST: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drafts {
    pub messages: Vec<Message>,
    pub comments: Vec<Comment>,
}

/// What stands in a message box. No session is one that nothing was said in yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Message {
    pub session: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Comment {
    pub at: Place,
    pub text: String,
}

/// Where a comment is written: on these lines of a file's old or new side, or as a reply.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub session: String,
    /// The checkout, or nothing for the session's folder.
    pub root: String,
    pub file: String,
    pub old: bool,
    pub from: u32,
    pub line: u32,
    pub reply: Option<u64>,
}

fn file(home: &Path) -> PathBuf {
    home.join("drafts.json")
}

impl Drafts {
    /// Those of the last time. A file that can't be read holds none.
    pub fn load(home: &Path) -> Self {
        let text = fs::read(file(home)).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    pub fn save(&self, home: &Path) -> io::Result<()> {
        let at = file(home);
        if *self == Self::default() {
            return match fs::remove_file(at) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let new = at.with_extension("json.new");
        // Nobody else has to read what its user thought better of.
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        f.write_all(&serde_json::to_vec(self)?)?;
        f.sync_all()?;
        fs::rename(new, at)
    }

    pub fn message(&self, session: &str) -> &str {
        let of = self.messages.iter().find(|m| m.session == session);
        of.map_or("", |m| m.text.as_str())
    }

    /// Whether that changes anything.
    pub fn set_message(&mut self, session: &str, text: &str) -> bool {
        let at = self.messages.iter().position(|m| m.session == session);
        match at {
            Some(at) if self.messages[at].text == text => return false,
            Some(at) if text.is_empty() => drop(self.messages.remove(at)),
            Some(at) => text.clone_into(&mut self.messages[at].text),
            None if text.is_empty() => return false,
            None => self.messages.push(Message {
                session: session.to_owned(),
                text: text.to_owned(),
            }),
        }
        let old = self.messages.len().saturating_sub(MOST);
        self.messages.drain(..old);
        true
    }

    pub fn comment(&self, at: &Place) -> &str {
        let of = self.comments.iter().find(|c| c.at == *at);
        of.map_or("", |c| c.text.as_str())
    }

    /// The one that was written last there.
    pub fn last_comment(&self, session: &str, root: &str) -> Option<&Comment> {
        let there = |c: &&Comment| c.at.session == session && c.at.root == root;
        self.comments.iter().rfind(there)
    }

    pub fn set_comment(&mut self, at: &Place, text: &str) -> bool {
        if self.comment(at) == text {
            return false;
        }
        self.comments.retain(|c| c.at != *at);
        if !text.is_empty() {
            self.comments.push(Comment {
                at: at.clone(),
                text: text.to_owned(),
            });
        }
        let old = self.comments.len().saturating_sub(MOST);
        self.comments.drain(..old);
        true
    }

    /// Takes away what belongs to a session that is gone.
    pub fn forget(&mut self, session: &str) -> bool {
        let had = (self.messages.len(), self.comments.len());
        self.messages.retain(|m| m.session != session);
        self.comments.retain(|c| c.at.session != session);
        had != (self.messages.len(), self.comments.len())
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn they_are_there_the_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut d = Drafts::load(dir.path());
        let at = Place {
            session: "s".into(),
            file: "a.rs".into(),
            line: 3,
            ..Place::default()
        };
        assert!(d.set_message("s", "half a thought") && !d.set_message("s", "half a thought"));
        assert!(d.set_comment(&at, "why?") && !d.set_comment(&at, "why?"));
        d.save(dir.path()).unwrap();
        let mode = fs::metadata(file(dir.path())).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(Drafts::load(dir.path()), d);
        assert_eq!(d.last_comment("s", "").unwrap().text, "why?");
        assert!(d.last_comment("s", "/other").is_none());

        assert!(d.set_message("s", "") && d.forget("s") && !d.forget("s"));
        d.save(dir.path()).unwrap();
        assert!(!file(dir.path()).exists());
        d.save(dir.path()).unwrap();
        fs::write(file(dir.path()), "{").unwrap();
        assert_eq!(Drafts::load(dir.path()), Drafts::default());
    }

    #[test]
    fn the_oldest_go_first() {
        let mut d = Drafts::default();
        for n in 0..MOST + 5 {
            d.set_message(&n.to_string(), "x");
        }
        assert_eq!(
            (d.messages.len(), d.message("4"), d.message("5")),
            (MOST, "", "x")
        );
    }
}
