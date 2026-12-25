//! What is kept about sessions for the people who own them: their place in the tree, where they
//! stand, and what goes with them. The model is never told of any of it.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};

use cheaphand_core::{
    Env, SessionInfo, list_sessions, load_about, losses, now_ms, save_about, spaces_left,
    write_whole,
};
use cheaphand_protocol::{
    About, AboutChange, Archived, AttachmentKind, Losses, Pulled, RpcError, Standing, pull_of,
};

/// Held while something kept about a session is read, changed and written again.
fn hold() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The saved sessions and what is kept about each.
struct Tree {
    all: Vec<(SessionInfo, About)>,
}

impl Tree {
    fn read(home: &Path) -> Self {
        let all = list_sessions(home).into_iter();
        Self {
            all: all
                .map(|s| (load_about(home, &s.id), s))
                .map(|(a, s)| (s, a))
                .collect(),
        }
    }

    fn get(&self, id: &str) -> Option<&(SessionInfo, About)> {
        self.all.iter().find(|s| s.0.id == id)
    }

    fn title(&self, id: &str) -> String {
        let t = self.get(id).map(|s| s.0.title.clone());
        t.unwrap_or_else(|| "a session that is gone".to_owned())
    }

    /// Which session each stands under.
    fn up(&self) -> HashMap<&str, &str> {
        let up = self.all.iter().filter_map(|(s, a)| {
            let parent = match a.parent.as_str() {
                "" => s.origin.from.as_str(),
                "-" => return None,
                p => p,
            };
            self.get(parent)?;
            Some((s.id.as_str(), parent))
        });
        up.collect()
    }

    /// It and all under it.
    fn family<'a>(&'a self, id: &'a str) -> Vec<&'a str> {
        let up = self.up();
        let under = |s: &str| {
            let mut seen = HashSet::new();
            let mut at = s;
            loop {
                if at == id {
                    return true;
                }
                match up.get(at) {
                    Some(p) if seen.insert(at) => at = p,
                    _ => return false,
                }
            }
        };
        let ids = self.all.iter().map(|s| s.0.id.as_str());
        let mut out: Vec<_> = ids.filter(|s| *s != id && under(s)).collect();
        out.insert(0, id);
        out
    }
}

fn save(home: &Path, id: &str, a: &About) -> Result<(), RpcError> {
    let wrong = |e| RpcError::failed(format!("What is kept about it can't be saved: {e}."));
    save_about(home, id, a).map_err(wrong)
}

/// Makes one change. `live` says that the session is open, and so may not be saved yet.
pub(crate) fn change(home: &Path, id: &str, live: bool, c: AboutChange) -> Result<About, RpcError> {
    let _held = hold();
    let t = Tree::read(home);
    let known = t.get(id).is_some();
    if !known && !live {
        return Err(RpcError::failed(format!("There is no session {id}.")));
    }
    match &c {
        AboutChange::Move { parent } if !matches!(parent.as_str(), "" | "-") => {
            if t.get(parent).is_none() {
                return Err(RpcError::failed(format!("There is no session {parent}.")));
            }
            if t.family(id).contains(&parent.as_str()) {
                return Err(RpcError::failed(
                    "A session can't stand under itself, or under one that stands under it.",
                ));
            }
        }
        AboutChange::Link { session, .. } => {
            if session == id {
                return Err(RpcError::failed("A session can't be linked to itself."));
            }
            if t.get(session).is_none() {
                return Err(RpcError::failed(format!("There is no session {session}.")));
            }
        }
        _ => {}
    }
    let mut a = load_about(home, id);
    a.apply(c, now_ms(), |s| t.title(s))
        .map_err(RpcError::bad)?;
    save(home, id, &a)?;
    Ok(a)
}

/// One more turn of it is over that nobody saw. Without that being written down it only shows as
/// read.
pub(crate) fn unread(home: &Path, id: &str) {
    let _held = hold();
    let mut a = load_about(home, id);
    if a.unread == 0 {
        (a.unread, a.turns) = (now_ms(), 0);
    }
    a.turns += 1;
    let _ = save_about(home, id, &a);
}

/// Its user has seen it. `true` if there was something unread.
pub(crate) fn read(home: &Path, id: &str) -> bool {
    let _held = hold();
    let mut a = load_about(home, id);
    if a.unread == 0 {
        return false;
    }
    (a.unread, a.turns) = (0, 0);
    save_about(home, id, &a).is_ok()
}

/// Puts a session away with all under it, or brings them back. `busy` are those at work or
/// waiting, by their ids.
pub(crate) fn archive(
    home: &Path,
    id: &str,
    on: bool,
    force: bool,
    busy: &[String],
) -> Result<Archived, RpcError> {
    let _held = hold();
    let t = Tree::read(home);
    if t.get(id).is_none() {
        return Err(RpcError::failed(format!("There is no session {id}.")));
    }
    let family = t.family(id);
    let mut out = Archived::default();
    if on && !force {
        let at_work = family.iter().filter(|s| busy.iter().any(|b| b == *s));
        out.busy = at_work.map(|s| t.title(s)).collect();
        if !out.busy.is_empty() {
            return Ok(out);
        }
    }
    let now = now_ms();
    // One that was put away before the others stays there when they come back.
    let when = |a: &About| {
        let away = |p: &&cheaphand_protocol::Past| p.text.starts_with("Status: Archive");
        a.past.iter().rev().find(away).map(|p| p.at)
    };
    let mine = t.get(id).and_then(|s| when(&s.1));
    for s in family {
        let Some((_, a)) = t.get(s) else { continue };
        let is = a.standing == Standing::Archived;
        if is == on || !on && when(a) != mine {
            continue;
        }
        let mut a = a.clone();
        let standing = if on { Standing::Archived } else { a.was };
        a.apply(AboutChange::Stand { standing }, now, |s| t.title(s))
            .map_err(RpcError::bad)?;
        save(home, s, &a)?;
        out.sessions.push(s.to_owned());
    }
    Ok(out)
}

/// What would go for good with these sessions.
pub(crate) fn lost_with(home: &Path, ids: &[String], open: &[PathBuf]) -> Losses {
    let folders = spaces_left(home, ids, open);
    Losses {
        losses: folders.iter().flat_map(|f| losses(f)).collect(),
        folders: folders.iter().map(|f| f.display().to_string()).collect(),
    }
}

// ------------------------------------------------------------ pull requests

/// What GitHub answers to the sign-in that `gh` has.
fn gh(env: &Env, path: &str, accept: &str) -> Result<Vec<u8>, RpcError> {
    let mut c = Command::new("gh");
    c.args(["api", "-H", &format!("Accept: {accept}"), path])
        .env_clear()
        .envs(env)
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null());
    let out = c.output().map_err(|_| {
        RpcError::failed("GitHub's program gh isn't installed. It reads pull requests.")
    })?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let why = said
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("it says nothing");
    Err(RpcError::failed(format!(
        "GitHub doesn't show it: {}.",
        why.trim().trim_start_matches("gh: ").trim_end_matches('.')
    )))
}

/// Largest diff that is passed on.
const MOST_DIFF: usize = 4 << 20;

/// Where a pull request is kept. No name on GitHub has a plus in it, so no two share a file.
fn kept_pull(home: &Path, repo: &str, n: u64) -> PathBuf {
    let name = format!("{}+{n}.json", repo.replace('/', "+"));
    home.join("pulls").join(name)
}

/// Reads a pull request, from what is kept of it unless `again`.
pub(crate) fn pull(home: &Path, env: &Env, url: &str, again: bool) -> Result<Pulled, RpcError> {
    let (repo, n) = pull_of(url)
        .ok_or_else(|| RpcError::bad(format!("\"{url}\" isn't a pull request on GitHub.")))?;
    let kept = kept_pull(home, &repo, n);
    if !again
        && let Ok(t) = fs::read_to_string(&kept)
        && let Ok(p) = serde_json::from_str(&t)
    {
        return Ok(p);
    }
    let at = format!("repos/{repo}/pulls/{n}");
    let v = gh(env, &at, "application/vnd.github+json")?;
    let v: serde_json::Value = serde_json::from_slice(&v)
        .map_err(|e| RpcError::failed(format!("What GitHub says can't be read: {e}.")))?;
    let diff = gh(env, &at, "application/vnd.github.v3.diff")?;
    let mut diff = String::from_utf8_lossy(&diff).into_owned();
    if diff.len() > MOST_DIFF {
        diff.truncate(diff.floor_char_boundary(MOST_DIFF));
    }
    let title = v["title"].as_str().unwrap_or_default().to_owned();
    let state = match v["state"].as_str() {
        _ if v["merged"] == true => "Merged",
        Some("closed") => "Closed",
        _ if v["draft"] == true => "Draft",
        _ => "Open",
    };
    let p = Pulled {
        about: format!("{state} · {title}"),
        title,
        head: v["head"]["sha"].as_str().unwrap_or_default().to_owned(),
        diff,
    };
    if let Some(dir) = kept.parent() {
        let _ = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir);
    }
    let _ = write_whole(&kept, &serde_json::to_string(&p).unwrap_or_default());
    say_everywhere(home, url, &p.about);
    Ok(p)
}

/// Writes how a pull request stands to every session that it is attached to.
fn say_everywhere(home: &Path, url: &str, about: &str) {
    let _held = hold();
    let same = |t: &str| pull_of(t) == pull_of(url);
    for (s, mut a) in Tree::read(home).all {
        let mut new = false;
        for p in &mut a.attachments {
            if p.kind == AttachmentKind::Pull && same(&p.target) && p.about != about {
                about.clone_into(&mut p.about);
                new = true;
            }
        }
        if new {
            let _ = save_about(home, &s.id, &a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_pull_requests_share_a_file() {
        let of = |repo: &str| kept_pull(Path::new("/h"), repo, 1);
        assert_eq!(of("a/b"), Path::new("/h/pulls/a+b+1.json"));
        assert_ne!(of("a-b/c"), of("a/b-c"));
    }
}
