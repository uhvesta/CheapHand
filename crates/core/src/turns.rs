//! The turns of a session: which message began each, and the project's files before and after it.
//! Kept in the session's folder, so that a session that is resumed can still go back.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use cheaphand_protocol::FileChange;
use serde::{Deserialize, Serialize};

use crate::config::write_whole;
use crate::snapshot::{Shadow, Snap, SnapError, TurnFiles};
use crate::store::session_dir;

/// The name of the point before the last rewind.
pub(crate) const BACK: &str = "back";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Turn {
    /// The runtime's id of the message, once known. A rewind of the files alone has none.
    pub event: String,
    pub before: Snap,
    pub after: Snap,
    pub files: Vec<FileChange>,
    /// It was cut off and `after` was taken later, so others may have had a hand in it.
    pub loose: bool,
}

/// What the last rewind can be taken back with: the session as it was, if it was left, and the
/// files as they were.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Back {
    pub session: String,
    pub files: Option<TurnFiles>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Turns {
    pub turns: Vec<Turn>,
    pub back: Option<Back>,
}

fn path(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("turns.json")
}

impl Turns {
    /// What was kept, and what there is to say of it if it can't be read. It is put aside then,
    /// since the next turn writes it anew.
    pub fn load(home: &Path, id: &str) -> (Self, Option<String>) {
        let at = path(home, id);
        let read = match fs::read(&at) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Default::default(),
            r => r.ok().and_then(|t| serde_json::from_slice(&t).ok()),
        };
        if let Some(t) = read {
            return (t, None);
        }
        let old = at.with_extension("json.damaged");
        let _ = fs::rename(&at, &old);
        let text = format!(
            "The record of what this session changed in files can't be read, so what earlier turns did can't be shown or taken back: {}. The files themselves are as they were.",
            old.display()
        );
        (Self::default(), Some(text))
    }

    /// Without it a later session can't go back that far, and everything else goes on.
    pub fn save(&self, home: &Path, id: &str) {
        let _ = fs::create_dir_all(session_dir(home, id));
        let _ = write_whole(
            &path(home, id),
            &serde_json::to_string(self).unwrap_or_default(),
        );
    }

    /// The copies that it needs.
    pub fn trees(&self) -> Vec<String> {
        let own = self.turns.iter().flat_map(|t| [&t.before, &t.after]);
        let back = self.back.iter().filter_map(|b| b.files.as_ref());
        let back = back.flat_map(|f| [&f.before, &f.after]);
        let all = own.chain(back).map(|s| s.tree.clone());
        let mut out: Vec<String> = all.filter(|t| !t.is_empty()).collect();
        out.dedup();
        out
    }

    /// The same with other copies in their places, which lack the files that are named with each.
    pub fn renamed(&self, new: &BTreeMap<String, (String, Vec<String>)>) -> Self {
        let mut out = self.clone();
        let own = out.turns.iter_mut();
        let own = own.flat_map(|t| [&mut t.before, &mut t.after]);
        let back = out.back.iter_mut().filter_map(|b| b.files.as_mut());
        let back = back.flat_map(|f| [&mut f.before, &mut f.after]);
        for s in own.chain(back) {
            if let Some((tree, without)) = new.get(&s.tree) {
                s.tree.clone_from(tree);
                s.skipped.extend(without.iter().cloned());
            }
        }
        out
    }

    /// The name a front end asks for a turn by.
    pub fn name(&self, i: usize) -> String {
        let event = &self.turns[i].event;
        if event.is_empty() {
            format!("#{i}")
        } else {
            event.clone()
        }
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        (0..self.turns.len()).find(|i| self.name(*i) == name)
    }

    /// The turns before the message `at`, or all of them.
    pub fn until(&self, at: &str) -> Vec<Turn> {
        self.turns
            .iter()
            .take_while(|t| at.is_empty() || t.event != at)
            .cloned()
            .collect()
    }

    /// What there is of the last rewind to take back.
    pub fn back_kind(&self) -> &'static str {
        match &self.back {
            Some(b) if b.session.is_empty() => "files",
            Some(b) if b.files.is_some() => "both",
            Some(_) => "talk",
            None => "",
        }
    }

    /// The turns that going back to `at` takes back. One whose copies are missing has nothing to give.
    pub fn taken_back(&self, at: &str) -> Vec<TurnFiles> {
        if at == BACK {
            return self.back.iter().filter_map(|b| b.files.clone()).collect();
        }
        let from = self.find(at).unwrap_or(self.turns.len());
        let whole = |t: &&Turn| !t.before.tree.is_empty() && !t.after.tree.is_empty();
        self.turns[from..]
            .iter()
            .filter(whole)
            .map(|t| TurnFiles {
                before: t.before.clone(),
                after: t.after.clone(),
                loose: t.loose,
            })
            .collect()
    }

    /// The tree before the turn `at`, or before the first one, and the one after the last turn since
    /// then that has one.
    pub fn since(&self, at: &str) -> Option<(String, String)> {
        if at.is_empty() {
            let first = self.turns.iter().position(|t| !t.before.tree.is_empty())?;
            return self.since(&self.name(first));
        }
        let turns = &self.turns[self.find(at)?..];
        let a = &turns.first()?.before.tree;
        let b = turns.iter().rev().map(|t| &t.after.tree);
        let b = b.into_iter().find(|t| !t.is_empty())?;
        (!a.is_empty()).then(|| (a.clone(), b.clone()))
    }

    /// The files that some turn changed, each once.
    pub fn touched(&self) -> Vec<String> {
        let all = self.turns.iter().flat_map(|t| &t.files);
        let all: BTreeSet<_> = all.map(|f| f.path.clone()).collect();
        all.into_iter().collect()
    }

    /// The tree that going back to `at` makes the files into.
    pub fn target(&self, at: &str) -> String {
        if at == BACK {
            return self
                .back
                .as_ref()
                .and_then(|b| b.files.as_ref())
                .map(|f| f.before.tree.clone())
                .unwrap_or_default();
        }
        self.find(at)
            .map(|i| self.turns[i].before.tree.clone())
            .unwrap_or_default()
    }
}

/// Work on the copies of a project's files, which may take a while.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Task {
    /// Copies the files, and lists what changed since that tree.
    Take {
        since: String,
    },
    Plan {
        turns: Vec<TurnFiles>,
    },
    Restore {
        to: String,
        seen: String,
        paths: Vec<String>,
    },
    /// What differs between two trees, of these files only if there are any.
    Diff {
        a: String,
        b: String,
        of: Vec<String>,
    },
}

#[derive(Debug)]
pub(crate) enum Outcome {
    Took {
        now: Snap,
        files: Vec<FileChange>,
    },
    Planned {
        now: Snap,
        files: Vec<FileChange>,
        left: Vec<String>,
    },
    Restored {
        files: TurnFiles,
        count: usize,
        failed: Vec<String>,
    },
    Diffed(String),
}

pub(crate) fn work(home: &Path, root: &Path, task: Task) -> Result<Outcome, SnapError> {
    let s = Shadow::open(home, root)?;
    Ok(match task {
        Task::Take { since } => {
            let now = s.take()?;
            let files = if since.is_empty() {
                Vec::new()
            } else {
                s.changes(&since, &now.tree)?
            };
            Outcome::Took { now, files }
        }
        Task::Plan { turns } => {
            let p = s.plan(&turns)?;
            Outcome::Planned {
                now: p.now,
                files: p.files,
                left: p.left,
            }
        }
        Task::Restore { to, seen, paths } => {
            let r = s.restore(&to, &seen, &paths)?;
            Outcome::Restored {
                files: TurnFiles {
                    before: r.now,
                    after: r.after,
                    loose: false,
                },
                count: r.count,
                failed: r.failed,
            }
        }
        Task::Diff { a, b, of } => Outcome::Diffed(s.diff(&a, &b, &of)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(event: &str, before: &str, after: &str) -> Turn {
        let snap = |t: &str| Snap {
            tree: t.into(),
            skipped: vec![],
        };
        Turn {
            event: event.into(),
            before: snap(before),
            after: snap(after),
            ..Turn::default()
        }
    }

    #[test]
    fn going_back_takes_back_what_came_after() {
        let mut t = Turns {
            turns: vec![turn("a", "1", "2"), turn("", "2", "3"), turn("b", "3", "")],
            back: None,
        };
        assert_eq!(
            (t.target("a"), t.target("#1"), t.target("b"), t.target("x")),
            ("1".into(), "2".into(), "3".into(), String::new())
        );
        let from = |at: &str| t.since(at).map(|s| s.0 + &s.1);
        assert_eq!(from("#1").as_deref(), Some("23"));
        assert_eq!(from("").as_deref(), Some("13"), "all turns");
        assert_eq!(
            (
                t.taken_back("a").len(),
                t.taken_back("b").len(),
                t.taken_back("x").len()
            ),
            (2, 0, 0)
        );
        assert_eq!((t.until("b").len(), t.until("").len()), (2, 3));
        t.back = Some(Back {
            session: "s".into(),
            files: Some(t.taken_back("a")[0].clone()),
        });
        assert_eq!((t.target(BACK), t.back_kind()), ("1".into(), "both"));
        let dir = tempfile::tempdir().unwrap();
        t.save(dir.path(), "s");
        assert_eq!(Turns::load(dir.path(), "s"), (t, None));

        let at = path(dir.path(), "s");
        fs::write(&at, b"{\"turns\":[\xff").unwrap();
        let (none, why) = Turns::load(dir.path(), "s");
        assert_eq!(none, Turns::default());
        let kept = at.with_extension("json.damaged");
        assert!(why.unwrap().contains(&kept.display().to_string()));
        assert!(kept.exists() && Turns::load(dir.path(), "s").1.is_none());
    }

    #[test]
    fn turns_of_an_earlier_version_are_read() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(session_dir(dir.path(), "s")).unwrap();
        let old = r#"{"turns":[{"event":"e","before":{"tree":"1","skipped":[]},"after":{"tree":"2","skipped":["big"]},"files":[{"path":"a","kind":"added","add":1,"del":0}],"loose":false}],"back":{"session":"x"}}"#;
        fs::write(path(dir.path(), "s"), old).unwrap();
        let (t, _) = Turns::load(dir.path(), "s");
        assert_eq!(
            (
                t.turns[0].after.skipped[0].as_str(),
                t.turns[0].files[0].add,
                t.back_kind()
            ),
            ("big", 1, "talk")
        );
    }
}
