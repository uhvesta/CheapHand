//! review-base, where an agent's change is a pull request that its user reviews: its program `rb`
//! writes there, and what it keeps is read from its file.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cheaphand_protocol::{RbReview, Sent, Side, Spot};
use serde::Deserialize;
use serde_json::Value;

use crate::checkout::{branch_at, count_changes, review};
use crate::config::Env;
use crate::spaces::{git, quiet_git};

/// Who an agent of cheaphand is there.
const US: &str = "CheapHand";

/// The variables by which `rb` marks what an agent's session writes, and one that keeps it from
/// another machine's reviews: for those it would push the branch.
pub(crate) const SESSION: &str = "RB_AGENT_SESSION";
const META: &str = "RB_AGENT_META";
const REMOTE: &str = "RB_REMOTE";

/// The mark on what the user said in cheaphand.
const VIA: (&str, &str) = ("via", "cheaphand");

/// Longest that it may take. It asks GitHub for the pull requests that a branch stands on.
const LONGEST: Duration = Duration::from_secs(60);

/// What review-base keeps, as far as it matters here.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct State {
    reviews: Vec<Kept>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Kept {
    number: u64,
    path: PathBuf,
    repo: Option<String>,
    title: Option<String>,
    base: String,
    branch: Option<String>,
    comments: Vec<RbComment>,
    context: Vec<Context>,
    /// When it was put away, in seconds of Unix time.
    archived: Option<u64>,
    closed: Option<Closed>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Closed {
    at: u64,
}

/// How a review stands there.
#[derive(Debug, Clone, Default)]
pub struct RbStands {
    pub number: u64,
    pub comments: Vec<RbComment>,
    /// When it was closed, merged or put away, in milliseconds of Unix time: the end of that
    /// second, since that is all that is known.
    pub closed: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Context {
    kind: String,
    body: Option<String>,
}

/// A comment on a line there, and what was said to it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RbComment {
    pub id: u64,
    pub path: String,
    pub line: u32,
    /// The first line, if it is about several.
    pub from: Option<u32>,
    side: String,
    /// What the line held.
    pub text: Option<String>,
    author: String,
    body: String,
    /// In seconds of Unix time.
    pub at: u64,
    pub resolved: bool,
    replies: Vec<Reply>,
    verdict: Option<String>,
    meta: Option<Meta>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Reply {
    author: String,
    body: String,
    at: u64,
    meta: Option<Meta>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Meta {
    session: Option<String>,
    extra: BTreeMap<String, String>,
}

/// Who said something there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RbBy {
    /// The user, in the browser or in their editor.
    User,
    /// The user, in cheaphand.
    Here,
    /// The agent of the session that asks.
    Agent,
    /// Another agent, or anybody else.
    Other(String),
}

/// One thing that was said there, and when, in seconds of Unix time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RbSaid {
    pub by: RbBy,
    pub text: String,
    pub at: u64,
}

impl RbComment {
    pub fn spot(&self) -> Spot {
        Spot {
            file: self.path.clone(),
            side: match self.side.as_str() {
                "base" => Side::Old,
                _ => Side::New,
            },
            line: self.line,
        }
    }

    /// The user agreed with what an agent found.
    pub fn accepted(&self) -> bool {
        self.verdict.as_deref() == Some("accepted")
    }

    /// All that was said, the oldest first. `me` is who the user is there. Only what has their name
    /// and no agent's mark is taken for theirs.
    pub fn said(&self, me: &str, session: &str) -> Vec<RbSaid> {
        let one = |author: &str, body: &str, at: u64, meta: Option<&Meta>| RbSaid {
            by: match meta {
                Some(m) if m.session.as_deref() == Some(session) => RbBy::Agent,
                Some(m) if m.session.is_some() => RbBy::Other(author.to_owned()),
                Some(m) if m.extra.get(VIA.0).is_some_and(|v| v == VIA.1) => RbBy::Here,
                _ if author == me => RbBy::User,
                _ => RbBy::Other(author.to_owned()),
            },
            text: body.trim().to_owned(),
            at,
        };
        let first = one(&self.author, &self.body, self.at, self.meta.as_ref());
        let rest = self.replies.iter();
        let rest = rest.map(|r| one(&r.author, &r.body, r.at, r.meta.as_ref()));
        std::iter::once(first).chain(rest).collect()
    }
}

/// The file in which review-base keeps its reviews.
pub fn rb_file(env: &Env) -> Option<PathBuf> {
    let get = |n: &str| env.get(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = get("RB_HOME").or_else(|| Some(get("HOME")?.join(".rb")))?;
    Some(home.join("state.json"))
}

fn state(env: &Env) -> Option<State> {
    serde_json::from_slice(&std::fs::read(rb_file(env)?).ok()?).ok()
}

/// How these reviews stand, by their numbers. `None` if that can't be read now, and nothing for a
/// review that is gone.
pub fn rb_stands(env: &Env, numbers: &[u64]) -> Option<Vec<RbStands>> {
    let mut all = state(env)?.reviews;
    all.retain(|r| numbers.contains(&r.number));
    let stands = |r: Kept| RbStands {
        number: r.number,
        comments: r.comments,
        closed: r
            .closed
            .map(|c| c.at)
            .or(r.archived)
            .map(|at| at * 1000 + 999),
    };
    Some(all.into_iter().map(stands).collect())
}

/// Who the user is in review-base: it goes by the same.
pub fn rb_user(env: &Env, root: &Path) -> String {
    let named = |n: &str| env.get(n).map(|v| v.trim().to_owned());
    let git = || git(root, &["config", "user.name"]).map(|n| n.trim().to_owned());
    let all = [named("GIT_AUTHOR_NAME"), git(), named("USER")];
    let mut all = all.into_iter().flatten().filter(|n| !n.is_empty());
    all.next().unwrap_or_else(|| "you".to_owned())
}

/// Whether a command sends a review with review-base's own program.
pub fn is_rb_submit(command: &str) -> bool {
    let mut words = command.split(|c: char| c.is_whitespace() || ";&|()".contains(c));
    words.any(|w| w == "rb" || w.ends_with("/rb")) && words.any(|w| w == "submit")
}

/// What review-base has under review in these checkouts, on the branch that each is on.
pub fn rb_reviews(env: &Env, roots: &[PathBuf]) -> Vec<Sent> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    let roots: Vec<_> = roots.iter().map(|r| real(r)).collect();
    let all = state(env).unwrap_or_default().reviews;
    all.into_iter()
        .filter_map(|r| {
            let root = real(&r.path);
            let branch = branch_at(&root);
            let named = r.branch.unwrap_or_default();
            if !roots.contains(&root) || !named.is_empty() && named != branch {
                return None;
            }
            let base = r.base.as_str();
            let base = base
                .strip_prefix("refs/rb/base/")
                .or_else(|| base.strip_prefix("refs/heads/"))
                .unwrap_or(base)
                .to_owned();
            let mut said = r.context.into_iter().filter(|c| c.kind == "description");
            let now = review(&root, "", &base).ok()?;
            let (files, add, del) = count_changes(&now.diff);
            let folder = root.file_name().unwrap_or_default().to_string_lossy();
            let slug = r.repo.unwrap_or_else(|| format!("local/{folder}"));
            Some(Sent {
                root: root.display().to_string(),
                branch,
                base,
                title: r.title.unwrap_or_default(),
                body: said.next_back().map(|c| c.body.unwrap_or_default()),
                files,
                add,
                del,
                rb: (r.number > 0).then(|| RbReview {
                    number: r.number,
                    link: format!("http://localhost:7420/{slug}/pull/{}", r.number),
                }),
            })
        })
        .collect()
}

/// The program `rb`, to be run with a session's environment.
pub struct ReviewBase<'a> {
    env: &'a Env,
    program: PathBuf,
}

/// For whom it writes: the agent of a session, or the user.
#[derive(Debug, Clone, Copy)]
pub enum RbFor<'a> {
    /// With the kind of chat that says it, if that is beside the session.
    Agent(&'a str, &'a str),
    User,
}

impl<'a> ReviewBase<'a> {
    /// `None` where it isn't installed. Another program is called `rb` as well.
    pub fn find(env: &'a Env) -> Option<Self> {
        let path = env.get("PATH")?;
        let all = std::env::split_paths(path).filter(|d| d.is_absolute());
        let mut all = all.map(|d| d.join("rb")).filter(|p| p.is_file());
        all.find_map(|program| {
            let r = Self { env, program };
            let version = r.run(Path::new("/"), RbFor::User, &["--version"], "");
            let version = version.ok()?;
            let is = version.strip_prefix("rb ")?;
            is.starts_with(|c: char| c.is_ascii_digit()).then_some(r)
        })
    }

    /// Opens the change as a pull request there, or brings the one of that checkout up to date.
    ///
    /// # Errors
    /// Says why it didn't take it.
    pub fn submit(&self, s: &Sent, session: &str) -> Result<RbReview, String> {
        let at = Path::new(&s.root);
        let is = |name: &str| {
            let commit = format!("{name}^{{commit}}");
            git(at, &["rev-parse", "--verify", "-q", &commit]).map(|c| c.trim().to_owned())
        };
        // Against the last commit, that is named: the next one is part of the change.
        let base = match s.base.as_str() {
            "" => is("HEAD").ok_or("there is no commit yet")?,
            b if is(b).is_some() => b.to_owned(),
            b => format!("origin/{b}"),
        };
        let mut args = vec!["submit", &s.root, "--as", US, "--json", "--base", &base];
        if !s.title.is_empty() {
            args.extend(["--title", &s.title]);
        }
        if s.body.is_some() {
            args.extend(["--body", "-"]);
        }
        let body = s.body.as_deref().unwrap_or_default();
        let v = self.json(at, RbFor::Agent(session, ""), &args, body)?;
        Ok(RbReview {
            number: v["number"].as_u64().ok_or("it gave no number")?,
            link: v["link"].as_str().unwrap_or_default().to_owned(),
        })
    }

    /// Puts what the user said about a line on it.
    ///
    /// # Errors
    /// Says why it didn't take it.
    pub fn comment(&self, root: &Path, review: u64, at: &Spot, text: &str) -> Result<(), String> {
        let place = format!("{}:{}", at.file, at.line);
        let review = review.to_string();
        let mut args = vec!["comment", &place, "-", "--in", &review, "--json"];
        if at.side == Side::Old {
            args.push("--base");
        }
        self.json(root, RbFor::User, &args, text).map(drop)
    }

    /// Answers the comment `id`.
    ///
    /// # Errors
    /// Says why it didn't take it.
    pub fn reply(
        &self,
        root: &Path,
        review: u64,
        id: u64,
        by: RbFor<'_>,
        text: &str,
    ) -> Result<(), String> {
        let (review, id) = (review.to_string(), id.to_string());
        let mut args = vec!["reply", &id, "-", "--in", &review, "--json"];
        let who = match by {
            RbFor::Agent(_, "") => US.to_owned(),
            RbFor::Agent(_, kind) => format!("{US} @{kind}"),
            RbFor::User => String::new(),
        };
        if !who.is_empty() {
            args.extend(["--as", &who]);
        }
        self.json(root, by, &args, text).map(drop)
    }

    /// Resolves the comment `id` for the user, or opens it again.
    ///
    /// # Errors
    /// Says why it didn't.
    pub fn resolve(&self, root: &Path, review: u64, id: u64, on: bool) -> Result<(), String> {
        let (review, id) = (review.to_string(), id.to_string());
        let how = if on { "--reviewer" } else { "--undo" };
        let args = ["resolve", &id, how, "--in", &review, "--json"];
        self.json(root, RbFor::User, &args, "").map(drop)
    }

    fn json(&self, at: &Path, by: RbFor<'_>, args: &[&str], input: &str) -> Result<Value, String> {
        let out = self.run(at, by, args, input)?;
        serde_json::from_str(&out).map_err(|e| format!("its answer can't be read: {e}"))
    }

    fn run(&self, at: &Path, by: RbFor<'_>, args: &[&str], input: &str) -> Result<String, String> {
        let mut c = Command::new(&self.program);
        c.args(args)
            .env_clear()
            .envs(self.env)
            .envs(quiet_git(
                at,
                self.env.get("GIT_CONFIG_COUNT").map(String::as_str),
            ))
            .env("GIT_TERMINAL_PROMPT", "0")
            .env(REMOTE, "off")
            .env_remove(SESSION);
        match by {
            RbFor::Agent(session, _) => c
                .env(SESSION, session)
                .env(META, format!("tool={US},resume=cheaphand -r {session}")),
            RbFor::User => c.env(META, format!("{}={}", VIA.0, VIA.1)),
        };
        let mut child = c
            .current_dir(at)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("it can't be started: {e}"))?;
        let (input, to) = (input.to_owned(), child.stdin.take());
        std::thread::spawn(move || to.map(|mut to| to.write_all(input.as_bytes())));
        let out = read_all(child.stdout.take());
        let err = read_all(child.stderr.take());
        let since = Instant::now();
        let done = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s.success(),
                Ok(None) if since.elapsed() < LONGEST => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("it took too long".to_owned());
                }
            }
        };
        if done {
            return Ok(out.join().unwrap_or_default());
        }
        let err = err.join().unwrap_or_default();
        let why = err.trim();
        Err(why.strip_prefix("rb: ").unwrap_or(why).to_owned())
    }
}

fn read_all(from: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut all = Vec::new();
        if let Some(mut from) = from {
            let _ = from.read_to_end(&mut all);
        }
        String::from_utf8_lossy(&all).into_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_users_own_words_count_as_theirs() {
        let c: RbComment = serde_json::from_str(
            r#"{"id": 1, "path": "a.rs", "line": 3, "side": "base", "author": "Jeff", "body": " why? ", "at": 5,
                "replies": [
                    {"author": "CheapHand", "body": "so", "at": 6, "meta": {"session": "s"}},
                    {"author": "Jeff", "body": "an agent as its user", "at": 7, "meta": {"session": "t"}},
                    {"author": "Claude Code", "body": "I think", "at": 8},
                    {"author": "Jeff", "body": "from here", "at": 9, "meta": {"cwd": "/", "extra": {"via": "cheaphand"}}}
                ]}"#,
        )
        .unwrap();
        let by: Vec<_> = c.said("Jeff", "s").into_iter().map(|s| s.by).collect();
        let other = |n: &str| RbBy::Other(n.to_owned());
        assert_eq!(
            by,
            [
                RbBy::User,
                RbBy::Agent,
                other("Jeff"),
                other("Claude Code"),
                RbBy::Here
            ]
        );
        assert_eq!(
            (c.said("Jeff", "s")[0].text.as_str(), c.spot().side),
            ("why?", Side::Old)
        );
    }
}
