//! How an agent's change gets to its user for review: the command `cheaphand review` writes down what
//! it is asked for in a folder of the session, and the server takes it from there. So it works in a
//! sandbox as well, which the server can't be reached from.
//!
//! The skill that tells of it comes with the program.

use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_protocol::Sent;
use serde_json::Value;

use crate::checkout::{branch_at, count_changes, review};
use crate::config::{Env, write_whole};
use crate::skills::{Skill, SkillFrom, read_skill};
use crate::spaces::git;
use crate::store::{now_ms, session_dir};

/// The variable that names the folder, for the commands of a session's agent.
pub const SENDS: &str = "CHEAPHAND_SENDS";

/// Cheaphand's own, in its folder: what it brings along, and the program by its name.
const OWN: &str = "own";
const NAME: &str = "send-review";
const TEXT: &str = include_str!("../skills/send-review/SKILL.md");

/// Longest description that is taken.
const MOST_BODY: usize = 200_000;

/// Where the commands of a session leave what they send.
pub fn sends_of(home: &Path, session: &str) -> PathBuf {
    session_dir(home, session).join("sends")
}

/// The skills that come with the program. They stand in files, as every skill does.
pub(crate) fn own_skills(home: &Path) -> Vec<Skill> {
    let at = home.join(OWN).join("skills").join(NAME).join("SKILL.md");
    if fs::read_to_string(&at).ok().as_deref() != Some(TEXT) {
        let made = at.parent().map_or(Ok(()), fs::create_dir_all);
        // Without it the model isn't told of something that it couldn't read.
        if made.and_then(|()| write_whole(&at, TEXT)).is_err() {
            return Vec::new();
        }
    }
    let skill = read_skill(TEXT, NAME, &at);
    let own = skill.map(|s| Skill {
        from: SkillFrom::Own,
        ..s
    });
    own.into_iter().collect()
}

/// Has `cheaphand` in a command mean the program that runs here, wherever that is.
pub(crate) fn name_program(home: &Path, env: &mut Env) {
    let own = std::env::current_exe().ok();
    let Some(own) = own.filter(|p| p.file_name().is_some_and(|n| n == "cheaphand")) else {
        return;
    };
    let dir = home.join(OWN).join("bin");
    let link = dir.join("cheaphand");
    if fs::read_link(&link).ok().as_ref() != Some(&own) {
        // Another one in its place at once, for a command that starts meanwhile.
        let new = dir.join(format!("new-{}", std::process::id()));
        let made = fs::create_dir_all(&dir)
            .and_then(|()| std::os::unix::fs::symlink(&own, &new))
            .and_then(|()| fs::rename(&new, &link));
        if made.is_err() {
            return;
        }
    }
    let path = env.get("PATH").cloned().unwrap_or_default();
    let dir = dir.display().to_string();
    if path.split(':').next() != Some(&dir) {
        env.insert("PATH".to_owned(), format!("{dir}:{path}"));
    }
}

/// Reads what is to be reviewed in the checkout around `cwd`, and leaves it in `to`. What comes back
/// says it in a line.
///
/// # Errors
/// Says to the agent why there is nothing to send.
pub fn send_review(
    to: &Path,
    cwd: &Path,
    title: &str,
    body: Option<String>,
    base: &str,
) -> Result<String, String> {
    let top = git(cwd, &["rev-parse", "--show-toplevel"]);
    let root =
        top.ok_or("This folder is in no Git checkout. Run it in the one that you changed")?;
    let root = root.trim_end().to_owned();
    let at = Path::new(&root);
    if !base.is_empty() {
        let known = format!("{base}^{{commit}}");
        git(at, &["rev-parse", "--verify", "-q", &known])
            .ok_or_else(|| format!("Git knows no branch or commit {base}"))?;
    }
    let r = review(at, "", base)?;
    let (files, add, del) = count_changes(&r.diff);
    let into = if r.base.is_empty() {
        "the last commit"
    } else {
        &r.base
    };
    if files == 0 {
        return Err(format!("Nothing is changed against {into}"));
    }
    if body.as_ref().is_some_and(|b| b.len() > MOST_BODY) {
        return Err("The description is too long".to_owned());
    }
    let sent = Sent {
        branch: branch_at(at),
        base: if base.is_empty() {
            r.base.clone()
        } else {
            base.to_owned()
        },
        root,
        title: title.split_whitespace().collect::<Vec<_>>().join(" "),
        body: body.map(|b| b.trim().to_owned()),
        files,
        add,
        del,
    };
    let text = serde_json::to_string(&sent).map_err(|e| e.to_string())?;
    let name = format!("{}-{}.json", now_ms(), std::process::id());
    fs::create_dir_all(to)
        .and_then(|()| write_whole(&to.join(name), &text))
        .map_err(|e| format!("It can't be sent: {e}"))?;
    let files = cheaphand_text::plural(files as usize, "file");
    Ok(format!(
        "Sent to the user for review: {files}, +{add} \u{2212}{del} against {into}."
    ))
}

/// Takes what was left in a session's folder, the oldest first.
pub fn take_sends(from: &Path) -> Vec<Sent> {
    let mut all: Vec<PathBuf> = fs::read_dir(from)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    all.sort();
    let read = |p: PathBuf| {
        let sent = fs::read(&p).ok()?;
        let _ = fs::remove_file(&p);
        serde_json::from_slice::<Sent>(&sent).ok()
    };
    let fits = |s: &Sent| Path::new(&s.root).is_absolute();
    all.into_iter().filter_map(read).filter(fits).collect()
}

/// Whether a command sends a review with review-base's own program.
pub fn is_rb_submit(command: &str) -> bool {
    let mut words = command.split(|c: char| c.is_whitespace() || ";&|()".contains(c));
    words.any(|w| w == "rb" || w.ends_with("/rb")) && words.any(|w| w == "submit")
}

/// What review-base has under review in these checkouts, on the branch that each is on.
pub fn rb_reviews(env: &Env, roots: &[PathBuf]) -> Vec<Sent> {
    let get = |n: &str| env.get(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    let Some(home) = get("RB_HOME").or_else(|| Some(get("HOME")?.join(".rb"))) else {
        return Vec::new();
    };
    let state = fs::read(home.join("state.json")).unwrap_or_default();
    let state: Value = serde_json::from_slice(&state).unwrap_or_default();
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    let roots: Vec<_> = roots.iter().map(|r| real(r)).collect();
    let all = state["reviews"].as_array().into_iter().flatten();
    all.filter_map(|r| {
        let root = real(Path::new(r["path"].as_str()?));
        let branch = branch_at(&root);
        let named = text(r, "branch");
        if !roots.contains(&root) || !named.is_empty() && named != branch {
            return None;
        }
        let base = text(r, "base");
        let base = base
            .strip_prefix("refs/rb/base/")
            .or_else(|| base.strip_prefix("refs/heads/"))
            .unwrap_or(&base)
            .to_owned();
        let context = r["context"].as_array().into_iter().flatten();
        let said = context
            .filter(|c| c["kind"] == "description")
            .map(|c| text(c, "body"))
            .next_back();
        let now = review(&root, "", &base).ok()?;
        let (files, add, del) = count_changes(&now.diff);
        Some(Sent {
            root: root.display().to_string(),
            branch,
            base,
            title: text(r, "title"),
            body: said,
            files,
            add,
            del,
        })
    })
    .collect()
}
