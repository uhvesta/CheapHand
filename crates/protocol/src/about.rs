//! What a person keeps about a session: where it stands, what it belongs to and what goes with it.
//! It is for people. The model is given none of it and isn't told that it is there. The one thing that
//! an agent puts here is its change, when it sends that for review.

use serde::{Deserialize, Serialize};

use crate::{Went, Why};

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
    /// A change that the session's agent sent to be reviewed.
    Review,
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
    /// The address, or the full path; of a review, that of its checkout.
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Box<Review>>,
}

/// What there is to say of a change that an agent sent for review.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Review {
    /// Which one of the session it is, from 1.
    pub number: u64,
    /// The description: Markdown.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
    /// The branch it is on, or nothing where none is checked out, and the one it is to go into.
    pub branch: String,
    pub base: String,
    pub files: u64,
    pub add: u64,
    pub del: u64,
    /// When it was sent first, in milliseconds of Unix time.
    pub first: u64,
    /// When it was sent last, in milliseconds of Unix time, and how often.
    pub sent: u64,
    pub times: u64,
    /// Nobody has looked at it since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub new: bool,
    /// Its user is through with it. It is open again once it is sent again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
    /// Its agent has what its user says of it, and hasn't come back with it yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub told: bool,
    /// The pull request that it is in review-base, where that is installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rb: Option<RbReview>,
}

/// A pull request in review-base.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RbReview {
    pub number: u64,
    /// The address of its page while `rb web` runs.
    pub link: String,
}

/// A change as it is sent for review.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sent {
    /// The checkout.
    pub root: String,
    pub branch: String,
    pub base: String,
    /// What isn't said stays as it was.
    pub title: String,
    pub body: Option<String>,
    pub files: u64,
    pub add: u64,
    pub del: u64,
    /// Where it is in review-base, once it is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rb: Option<RbReview>,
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
            AttachmentKind::Review => "REVIEW".to_owned(),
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
    /// What its agent came to when it worked by itself, until its user has seen it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub says: Option<Box<Why>>,
    /// An agent made it, and the user wrote in it all the same.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub wrote: bool,
    /// It goes on on another machine, and this is what stayed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub went: Option<Went>,
    /// The latest last.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub past: Vec<Past>,
    /// Instructions of its own.
    #[serde(skip_serializing_if = "OwnPrompt::is_none")]
    pub prompt: OwnPrompt,
}

/// What the agent of one session alone has in its system prompt. The agent of the session above it
/// may write that, and its user may change it or take it out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnPrompt {
    pub text: String,
    /// It stands in place of cheaphand's own prompt, and not behind it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub alone: bool,
    /// The user wrote it, or took it out. No agent writes over it then.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub theirs: bool,
}

/// Longest of it, in bytes.
const MOST_PROMPT: usize = 20_000;

impl OwnPrompt {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    /// As it is kept.
    ///
    /// # Errors
    /// Says that it is too long.
    pub fn new(text: &str, alone: bool, theirs: bool) -> Result<Self, String> {
        let text = text.trim().to_owned();
        if text.len() > MOST_PROMPT {
            return Err(
                "These instructions are too long. Put them into a file and name that.".to_owned(),
            );
        }
        Ok(Self {
            alone: alone && !text.is_empty(),
            text,
            theirs,
        })
    }
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
pub(crate) fn is_none(n: &u64) -> bool {
    *n == 0
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
fn is_open(s: &Standing) -> bool {
    *s == Standing::Open
}

const fn yes() -> bool {
    true
}

impl About {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether nobody ever did anything with it but put it away.
    pub fn is_untouched(&self) -> bool {
        let bare = Self {
            standing: Standing::Open,
            was: Standing::Open,
            past: Vec::new(),
            prompt: Some(self.prompt.clone())
                .filter(|p| p.theirs)
                .unwrap_or_default(),
            ..self.clone()
        };
        matches!(self.standing, Standing::Open | Standing::Archived) && bare.is_empty()
    }

    /// Takes in a change that was sent for review: a new one, or the one of that branch again. Its
    /// attachment has the id that comes back.
    pub fn sent(&mut self, s: Sent, now: u64) -> u64 {
        let reviews = || self.attachments.iter().filter_map(|a| a.review.as_ref());
        let last = reviews().map(|r| r.number).max().unwrap_or(0);
        let same = |a: &&mut Attachment| {
            a.target == s.root && a.review.as_ref().is_some_and(|r| r.branch == s.branch)
        };
        let id = self.attachments.iter().map(|a| a.id).max().unwrap_or(0) + 1;
        let there = self.attachments.iter_mut().find(same);
        let known = there.is_some();
        let a = match there {
            Some(a) => a,
            None => {
                // They come first, the latest at the top.
                self.attachments.insert(
                    0,
                    Attachment {
                        id,
                        kind: AttachmentKind::Review,
                        target: s.root,
                        ..Attachment::default()
                    },
                );
                &mut self.attachments[0]
            }
        };
        let mut r = a.review.take().unwrap_or_else(|| {
            Box::new(Review {
                number: last + 1,
                first: now,
                ..Review::default()
            })
        });
        if !s.title.is_empty() {
            a.name = s.title;
        }
        if let Some(body) = s.body {
            r.body = body;
        }
        (r.branch, r.base) = (s.branch, s.base);
        (r.files, r.add, r.del) = (s.files, s.add, s.del);
        (r.sent, r.times, r.new) = (now, r.times + 1, true);
        (r.done, r.told) = (false, false);
        r.rb = s.rb.or(r.rb);
        a.about = format!("+{} \u{2212}{}", r.add, r.del);
        if let Some(rb) = &r.rb {
            a.about
                .push_str(&format!(" \u{b7} review-base #{}", rb.number));
        }
        a.review = Some(r);
        let word = if known { "Review updated" } else { "Review" };
        let text = format!("{word}: {}", a.name);
        let id = a.id;
        self.remember(text, now);
        id
    }

    fn remember(&mut self, text: String, now: u64) {
        self.past.push(Past { at: now, text });
        let old = self.past.len().saturating_sub(MOST);
        self.past.drain(..old);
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
                    (self.unread, self.turns, self.says) = (0, 0, None);
                } else if self.unread == 0 {
                    self.unread = now;
                }
                return Ok(());
            }
            AboutChange::Looked { id } => {
                let all = self.attachments.iter_mut().filter(|a| a.id == id);
                for r in all.filter_map(|a| a.review.as_mut()) {
                    r.new = false;
                }
                return Ok(());
            }
            AboutChange::Dealt { id, on } => {
                let mut all = self.attachments.iter_mut();
                let Some(a) = all.find(|a| a.id == id && a.review.is_some()) else {
                    return Ok(());
                };
                if let Some(r) = &mut a.review {
                    if r.done == on {
                        return Ok(());
                    }
                    (r.done, r.new) = (on, false);
                }
                let word = if on { "Done with" } else { "Open again:" };
                format!("{word} {}", a.name)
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
            AboutChange::Prompt { text, alone } => {
                let new = OwnPrompt::new(&text, alone, true)?;
                if (&new.text, new.alone) == (&self.prompt.text, self.prompt.alone) {
                    return Ok(());
                }
                self.prompt = new;
                if self.prompt.text.is_empty() {
                    "Took out its instructions".to_owned()
                } else {
                    "Changed its instructions".to_owned()
                }
            }
        };
        self.remember(text, now);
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
    /// The review with this id was opened.
    Looked {
        id: u64,
    },
    /// Its user is through with the review with this id, or isn't after all.
    Dealt {
        id: u64,
        #[serde(default = "yes")]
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
    /// Instructions for its agent alone, or none any more without a text.
    Prompt {
        text: String,
        #[serde(default)]
        alone: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(t: &str) -> Option<(AttachmentKind, String, String)> {
        Attachment::read(t).map(|a| (a.kind, a.label(), a.name))
    }

    #[test]
    fn a_review_that_is_sent_again_is_the_same_one() {
        let mut a = About::default();
        let sent = |branch: &str, title: &str, body: Option<&str>| Sent {
            root: "/w".into(),
            branch: branch.into(),
            base: "main".into(),
            title: title.into(),
            body: body.map(Into::into),
            add: 3,
            ..Sent::default()
        };
        a.apply(
            AboutChange::Attach {
                target: "a/b#7".into(),
            },
            1,
            |_| String::new(),
        )
        .unwrap();
        let first = a.sent(sent("x", "One", Some("Why.")), 2);
        let looked = AboutChange::Looked { id: first };
        a.apply(looked, 3, |_| String::new()).unwrap();
        assert!(!a.attachments[0].review.as_ref().unwrap().new);
        assert_eq!(a.sent(sent("x", "", None), 4), first);
        let r = a.attachments[0].review.clone().unwrap();
        assert_eq!((a.attachments[0].name.as_str(), &*r.body), ("One", "Why."));
        assert_eq!((r.number, r.times, r.new, r.sent), (1, 2, true, 4));
        let is_done = |a: &About| a.attachments[0].review.as_ref().unwrap().done;
        let done = serde_json::from_str(r#"{"do": "dealt", "id": 2}"#).unwrap();
        a.apply(done, 4, |_| String::new()).unwrap();
        assert!(is_done(&a) && !a.attachments[0].review.as_ref().unwrap().new);
        a.sent(sent("x", "", None), 5);
        assert!(!is_done(&a), "there is something to look at again");
        assert_ne!(a.sent(sent("y", "Two", None), 5), first);
        assert_eq!(a.attachments[0].review.as_ref().unwrap().number, 2);
        assert_eq!(a.attachments.len(), 3);
        assert_eq!(a.past.last().unwrap().text, "Review: Two");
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
