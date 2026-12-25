//! What a person keeps about a session: where it stands, what it belongs to and what goes with it.
//! It is for people. The model is given none of it and isn't told that it is there.

use serde::{Deserialize, Serialize};

/// Where a session stands, as its owner says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    #[default]
    Open,
    Shelved,
    Done,
    /// Put away: it only shows among its like.
    Archived,
}

impl Standing {
    pub const ALL: [Self; 4] = [Self::Open, Self::Shelved, Self::Done, Self::Archived];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Shelved => "Shelved",
            Self::Done => "Done",
            Self::Archived => "Archive",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    /// A pull request on GitHub.
    Pull,
    /// Any other page.
    #[default]
    Web,
    /// A file, which stays where it is.
    File,
}

/// A pull request, a page or a file that goes with a session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attachment {
    pub id: u64,
    pub kind: AttachmentKind,
    /// `owner/repo #142`, a page without its protocol, or the name of a file.
    pub name: String,
    /// What there is to say under it: how large it is, or how a pull request stands.
    pub about: String,
    /// The address, or the full path.
    pub target: String,
}

impl Attachment {
    /// Reads what somebody pasted or dropped. `None` if it is neither an address nor a full path.
    pub fn read(target: &str) -> Option<Self> {
        let target = target.trim();
        if target.is_empty() || target.contains(char::is_whitespace) && !target.starts_with('/') {
            return None;
        }
        if let Some((repo, n)) = pull_of(target) {
            return Some(Self {
                kind: AttachmentKind::Pull,
                name: format!("{repo} #{n}"),
                about: "Pull request on GitHub".to_owned(),
                target: format!("https://github.com/{repo}/pull/{n}"),
                ..Self::default()
            });
        }
        let page = target.strip_prefix("https://");
        if let Some(page) = page.or_else(|| target.strip_prefix("http://")) {
            let host = page.split(['/', '?', '#']).next().unwrap_or_default();
            if host.is_empty() {
                return None;
            }
            let name = page.trim_end_matches('/');
            return Some(Self {
                kind: AttachmentKind::Web,
                name: name.strip_prefix("www.").unwrap_or(name).to_owned(),
                about: host.to_owned(),
                target: target.to_owned(),
                ..Self::default()
            });
        }
        let name = target.rsplit('/').next().filter(|n| !n.is_empty())?;
        target.starts_with('/').then(|| Self {
            kind: AttachmentKind::File,
            name: name.to_owned(),
            target: target.to_owned(),
            ..Self::default()
        })
    }

    /// The short word on its label: `PR`, `LINK`, or what kind of file it is.
    pub fn label(&self) -> String {
        match self.kind {
            AttachmentKind::Pull => "PR".to_owned(),
            AttachmentKind::Web => "LINK".to_owned(),
            AttachmentKind::File => match self.name.rsplit_once('.') {
                Some((_, "patch")) => "DIFF".to_owned(),
                Some((stem, end)) if !stem.is_empty() && (1..=4).contains(&end.len()) => {
                    end.to_uppercase()
                }
                _ => "FILE".to_owned(),
            },
        }
    }
}

/// `owner/repo` and the number of a pull request, of its address or of `owner/repo#142`.
pub fn pull_of(target: &str) -> Option<(String, u64)> {
    let plain = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    let (owner, repo, n) = if let Some(rest) = target.strip_prefix("https://github.com/") {
        let mut parts = rest.split(['/', '?', '#']);
        let (owner, repo) = (parts.next()?, parts.next()?);
        if parts.next() != Some("pull") {
            return None;
        }
        (owner, repo, parts.next()?)
    } else {
        let (repo, n) = target.split_once('#')?;
        let (owner, repo) = repo.split_once('/')?;
        (owner, repo, n)
    };
    let fits = plain(owner) && plain(repo) && n.bytes().all(|b| b.is_ascii_digit());
    fits.then(|| Some((format!("{owner}/{repo}"), n.parse().ok()?)))?
}

/// The pull request that a session was opened for, whose code is checked out where it works.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PullOf {
    /// `owner/repo#142`.
    pub name: String,
    pub title: String,
    /// The branch that it is to go into.
    pub base: String,
    /// `Open`, `Draft`, `Merged` or `Closed`.
    pub state: String,
    /// The commit that the checkout was made from, and the latest that GitHub has.
    pub head: String,
    pub latest: String,
    /// How many commits came since then.
    pub newer: u64,
    /// The commits that were there are no longer part of it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rewritten: bool,
}

impl PullOf {
    /// The address of its page.
    pub fn url(&self) -> String {
        match pull_of(&self.name) {
            Some((repo, n)) => format!("https://github.com/{repo}/pull/{n}"),
            None => String::new(),
        }
    }

    /// What is new on GitHub, in a few words, or nothing.
    pub fn news(&self) -> String {
        match self.newer {
            _ if self.rewritten => "rewritten since".to_owned(),
            0 => String::new(),
            1 => "1 new commit".to_owned(),
            n => format!("{n} new commits"),
        }
    }
}

/// A line from one session to another.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkTo {
    pub session: String,
    /// What the other is to this one, such as `blocked by`; mostly empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
}

/// Something that was changed here, and when, in milliseconds of Unix time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Past {
    pub at: u64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub standing: Standing,
    /// Where it stood when it was archived, which is where it goes back to.
    #[serde(skip_serializing_if = "is_open")]
    pub was: Standing,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// The session it stands under. Empty for the one it was made from, if there is one; `-` for
    /// none in any case.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkTo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull: Option<PullOf>,
    /// Since when something in it is unread, in milliseconds of Unix time, or 0; and how many turns
    /// that is.
    #[serde(skip_serializing_if = "is_none")]
    pub unread: u64,
    #[serde(skip_serializing_if = "is_none")]
    pub turns: u64,
    /// The latest last.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub past: Vec<Past>,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
fn is_none(n: &u64) -> bool {
    *n == 0
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
fn is_open(s: &Standing) -> bool {
    *s == Standing::Open
}

impl About {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Makes a change, and remembers that at `now`. `title` gives the title of a session.
    ///
    /// # Errors
    /// Says why it can't be, to the user.
    pub fn apply(
        &mut self,
        change: AboutChange,
        now: u64,
        title: impl Fn(&str) -> String,
    ) -> Result<(), String> {
        let text = match change {
            AboutChange::Stand { standing } => {
                if standing == self.standing {
                    return Ok(());
                }
                if standing == Standing::Archived {
                    self.was = self.standing;
                } else {
                    self.was = Standing::Open;
                }
                self.standing = standing;
                format!("Status: {}", standing.name())
            }
            AboutChange::Pin { on } => {
                self.pinned = on;
                return Ok(());
            }
            AboutChange::Unread { on } => {
                if !on {
                    (self.unread, self.turns) = (0, 0);
                } else if self.unread == 0 {
                    self.unread = now;
                }
                return Ok(());
            }
            AboutChange::Tag { tag, on } => {
                let tag = tag.trim().trim_start_matches('#').to_owned();
                if tag.is_empty() || tag.contains(char::is_whitespace) || tag.len() > 60 {
                    return Err("A tag is one short word.".to_owned());
                }
                let had = self.tags.contains(&tag);
                match (on, had) {
                    (true, false) => self.tags.push(tag.clone()),
                    (false, true) => self.tags.retain(|t| *t != tag),
                    _ => return Ok(()),
                }
                format!("{} #{tag}", if on { "Tagged" } else { "Took off" })
            }
            AboutChange::Move { parent } => {
                let text = match parent.as_str() {
                    "" | "-" => "Moved to the top".to_owned(),
                    p => format!("Moved under {}", title(p)),
                };
                self.parent = parent;
                text
            }
            AboutChange::Link { session, label } => {
                let label = label.trim().to_owned();
                let text = format!("Linked to {}", title(&session));
                match self.links.iter_mut().find(|l| l.session == session) {
                    Some(l) => l.label = label,
                    None => self.links.push(LinkTo { session, label }),
                }
                text
            }
            AboutChange::Unlink { session } => {
                self.links.retain(|l| l.session != session);
                format!("Took the link to {} off", title(&session))
            }
            AboutChange::Attach { target } => {
                let Some(mut a) = Attachment::read(&target) else {
                    return Err(format!(
                        "\"{target}\" is neither a link nor the full path of a file."
                    ));
                };
                if self.attachments.iter().any(|o| o.target == a.target) {
                    return Ok(());
                }
                if self.attachments.len() >= MOST {
                    return Err(format!("A session has room for {MOST} attachments."));
                }
                a.id = self.attachments.iter().map(|a| a.id).max().unwrap_or(0) + 1;
                let text = format!("Attached {}", a.name);
                self.attachments.push(a);
                text
            }
            AboutChange::Detach { id } => {
                let Some(at) = self.attachments.iter().position(|a| a.id == id) else {
                    return Ok(());
                };
                format!("Removed {}", self.attachments.remove(at).name)
            }
        };
        self.past.push(Past { at: now, text });
        let old = self.past.len().saturating_sub(MOST);
        self.past.drain(..old);
        Ok(())
    }
}

/// How many attachments, and how many past changes, are kept.
const MOST: usize = 100;

/// One change to it, which is what `about.change` takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum AboutChange {
    Stand {
        standing: Standing,
    },
    Pin {
        on: bool,
    },
    /// Marks it as unread, or as read.
    Unread {
        on: bool,
    },
    Tag {
        tag: String,
        on: bool,
    },
    Move {
        parent: String,
    },
    Link {
        session: String,
        label: String,
    },
    Unlink {
        session: String,
    },
    Attach {
        target: String,
    },
    Detach {
        id: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &str) -> Option<(AttachmentKind, String, String)> {
        Attachment::read(t).map(|a| (a.kind, a.label(), a.name))
    }

    #[test]
    fn what_is_pasted_is_told_apart() {
        use AttachmentKind::{File, Pull, Web};
        let is = |k, l: &str, n: &str| Some((k, l.to_owned(), n.to_owned()));
        for (t, want) in [
            ("https://github.com/a/b/pull/12", is(Pull, "PR", "a/b #12")),
            (
                " https://github.com/a/b.c/pull/12/files#diff-1 ",
                is(Pull, "PR", "a/b.c #12"),
            ),
            ("a/b#7", is(Pull, "PR", "a/b #7")),
            (
                "https://github.com/a/b/issues/3",
                is(Web, "LINK", "github.com/a/b/issues/3"),
            ),
            ("https://www.example.com/", is(Web, "LINK", "example.com")),
            ("/tmp/my trace.log", is(File, "LOG", "my trace.log")),
            ("/tmp/fix.patch", is(File, "DIFF", "fix.patch")),
            ("/tmp/Makefile", is(File, "FILE", "Makefile")),
            ("https://", None),
            ("two words", None),
            ("src/cart.rs", None),
            ("", None),
        ] {
            assert_eq!(read(t), want, "{t}");
        }
    }
}
