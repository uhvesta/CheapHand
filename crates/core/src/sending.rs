//! How an agent's change gets to its user for review: the command `cheaphand review` writes down what
//! it is asked for in a folder of the session, and the server takes it from there. So it works in a
//! sandbox as well, which the server can't be reached from. What is laid out under
//! a session goes the same way, with `cheaphand intents lay`.
//!
//! The skills that tell of them come with the program.

use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_protocol::{About, Laid, Sent};

use crate::checkout::{branch_at, count_changes, review};
use crate::config::{Env, write_whole};
use crate::skills::OWN;
use crate::spaces::git;
use crate::store::{ABOUT, now_ms, session_dir};

/// The variable that names the folder, for the commands of a session's agent.
pub const SENDS: &str = "CHEAPHAND_SENDS";

pub(crate) const NAME: &str = "send-review";
pub(crate) const TREE: &str = "lay-out";
/// How a tree is written, for an agent that doesn't have the skill in its conversation any more.
const LAID: &str = "It is a list of what goes under this session, each with a \"title\", an \"intent\" if it is clear what done means and else \"open\", and with \"under\" for what goes under that. What this session itself is for goes under the id \"this\"";
/// How the files end with what is laid out under a session.
const TREES: &str = "tree";
#[cfg(test)]
const TEXT: &str = include_str!("../skills/send-review/SKILL.md");

/// Longest description that is taken.
const MOST_BODY: usize = 200_000;

/// Where the commands of a session leave what they send.
pub fn sends_of(home: &Path, session: &str) -> PathBuf {
    session_dir(home, session).join("sends")
}

/// Has `cheaphand` in a command mean the program that runs here, wherever that is.
pub fn name_program(home: &Path, env: &mut Env) {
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
    let branch = branch_at(at);
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let body = match body {
        Some(b) => Some(described(&b)?),
        None if was_described(to, &root, &branch) => None,
        None => {
            return Err(format!(
                "It needs a title and a description: add --title TITLE --body - and give that on standard input. {}",
                sections()
            ));
        }
    };
    let sent = Sent {
        base: match base {
            "" => base_ref(at, &r.base),
            b => b.to_owned(),
        },
        branch,
        root,
        title,
        body,
        rb: None,
        files,
        add,
        del,
    };
    let text = serde_json::to_string(&sent).map_err(|e| e.to_string())?;
    leave(to, "json", &text)?;
    let files = cheaphand_text::plural(files as usize, "file");
    Ok(format!(
        "Sent to the user for review: {files}, +{add} \u{2212}{del} against {into}."
    ))
}

/// Leaves what is to be laid out under the session in `to`, and says by which name.
///
/// # Errors
/// Says to the agent what is wrong with it.
pub fn send_tree(to: &Path, text: &str) -> Result<String, String> {
    Laid::read(text).map_err(|e| format!("{e} {LAID}"))?;
    leave(to, TREES, text)
}

fn leave(to: &Path, kind: &str, text: &str) -> Result<String, String> {
    let name = format!("{}-{}.{kind}", now_ms(), std::process::id());
    fs::create_dir_all(to)
        .and_then(|()| write_whole(&to.join(&name), text))
        .map_err(|e| format!("It can't be sent: {e}"))?;
    Ok(name)
}

/// What was left to be laid out under a session, the oldest first, or only that of this name. It is
/// gone from there then.
pub fn take_trees(from: &Path, name: Option<&str>) -> Vec<Vec<Laid>> {
    let mut out = Vec::new();
    let is = |p: &Path| name.is_none_or(|n| p.file_name().is_some_and(|f| f == n));
    for p in left_in(from, TREES).into_iter().filter(|p| is(p)) {
        let read = fs::read_to_string(&p).ok();
        let read = read.and_then(|t| Laid::read(&t).ok());
        took_send(&p, read.is_some());
        out.extend(read);
    }
    out
}

fn left_in(from: &Path, kind: &str) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(from)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == kind))
        .collect();
    all.sort();
    all
}

/// Whether the review that this brings up to date has a description. `to` is in the folder where that
/// is kept; what can't be read there is no reason to refuse.
fn was_described(to: &Path, root: &str, branch: &str) -> bool {
    let about = match fs::read(to.with_file_name(ABOUT)) {
        Ok(about) => about,
        Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
    };
    let Ok(about) = serde_json::from_slice::<About>(&about) else {
        return true;
    };
    let mut all = about.attachments.iter().filter(|a| a.target == root);
    all.any(|a| {
        let r = a.review.as_ref();
        r.is_some_and(|r| r.branch == branch && !r.body.is_empty())
    })
}

/// The branch `base` as Git finds it again: that of `origin`, where it is that one which the change
/// was compared with, as on the main branch itself.
fn base_ref(at: &Path, base: &str) -> String {
    let left = |b: &str| git(at, &["merge-base", "HEAD", b]);
    let far = format!("origin/{base}");
    match left(&far) {
        Some(l) if !base.is_empty() && left(base) != Some(l.clone()) => far,
        _ => base.to_owned(),
    }
}

/// What was left in a session's folder, the oldest first: each with its file, which stays until
/// [`took_send`] takes it away.
pub fn read_sends(from: &Path) -> Vec<(PathBuf, Option<Sent>)> {
    let read = |p: PathBuf| {
        let sent = fs::read(&p).ok();
        let sent = sent.and_then(|s| serde_json::from_slice::<Sent>(&s).ok());
        let fits = sent.filter(|s| Path::new(&s.root).is_absolute());
        (p, fits)
    };
    left_in(from, "json").into_iter().map(read).collect()
}

/// The file has been dealt with. One that couldn't be read is kept beside the others, by another
/// name.
pub fn took_send(file: &Path, read: bool) {
    let _ = if read {
        fs::remove_file(file)
    } else {
        fs::rename(file, file.with_extension("damaged"))
    };
}

/// The sections of a description, and whether one can do without each. What they are for, and how
/// they are written, only stands in the skill.
const SECTIONS: [(&str, bool); 7] = [
    ("What", true),
    ("Why", true),
    ("Approach", true),
    ("When it fails", false),
    ("Tradeoffs", false),
    ("Gotchas", false),
    ("Tested", true),
];

/// What a description is made of, for an agent that doesn't have the skill in its conversation.
fn sections() -> String {
    let of = |always: bool| {
        let all = SECTIONS.iter().filter(|s| s.1 == always);
        let all: Vec<_> = all.map(|s| format!("**{}:**", s.0)).collect();
        all.join(", ")
    };
    format!(
        "It has the sections {}, and {} where there is something to say",
        of(true),
        of(false)
    )
}

/// Which section a line begins, and what stands behind its name. Models don't all write it the same.
fn section_of(line: &str) -> Option<(usize, &str)> {
    let from = line.trim_start().trim_start_matches(['#', '*', ' ']);
    if from.len() == line.trim_start().len() {
        return None;
    }
    let at = SECTIONS.iter().position(|(name, _)| {
        let head = from.get(..name.len());
        head.is_some_and(|h| h.eq_ignore_ascii_case(name))
            && !from[name.len()..].starts_with(|c: char| c.is_alphanumeric())
    })?;
    let rest = &from[SECTIONS[at].0.len()..];
    let text = rest.trim_start_matches(['*', ':', ' ']);
    // Not a sentence in bold that begins with that word.
    let head = &rest[..rest.len() - text.len()];
    (text.is_empty() || head.contains(':')).then_some((at, text))
}

/// A description without the sections that say nothing.
///
/// # Errors
/// Names those that it lacks.
fn described(body: &str) -> Result<String, String> {
    let mut parts: Vec<(Option<usize>, Vec<&str>, String)> = vec![(None, vec![], String::new())];
    let mut fence = false;
    for line in body.lines() {
        let head = section_of(line).filter(|_| !fence);
        fence ^= line.trim_start().starts_with("```");
        if let Some((at, text)) = head {
            parts.push((Some(at), vec![line], text.to_owned()));
        } else if let Some((_, lines, text)) = parts.last_mut() {
            lines.push(line);
            text.push_str(line);
        }
    }
    let empty = |text: &str| {
        let said = text.trim().trim_matches(['.', '-', '*', ' ']);
        said.is_empty() || ["none", "n/a", "nothing"].contains(&said.to_lowercase().as_str())
    };
    parts.retain(|(at, _, text)| at.is_none() || !empty(text));
    let has = |i: usize| parts.iter().any(|p| p.0 == Some(i));
    let lacks = (0..SECTIONS.len()).filter(|i| SECTIONS[*i].1 && !has(*i));
    let lacks: Vec<_> = lacks.map(|i| format!("**{}:**", SECTIONS[i].0)).collect();
    if !lacks.is_empty() {
        return Err(format!(
            "The description lacks {}. {}",
            lacks.join(", "),
            sections()
        ));
    }
    let lines: Vec<&str> = parts.into_iter().flat_map(|p| p.1).collect();
    Ok(lines.join("\n").trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "**What:** The coupon counts once.\n\n**Why:** It was taken off twice.\n\n**Approach:**\n- Start at `cart.rs`.\n\n**Tested:** The unit tests pass.";

    #[test]
    fn a_description_has_its_sections() {
        assert_eq!(described(GOOD).unwrap(), GOOD);
        let why = described("**What:** x\n\n**Tested:**\n\n## Approach\ny").unwrap_err();
        assert!(
            why.contains("lacks **Why:**, **Tested:**. It has the sections **What:**, "),
            "{why}"
        );
        // What says nothing goes, however the names are written.
        let more = GOOD.replace(
            "**Tested:**",
            "**Tradeoffs:** None.\n\n**Gotchas:**\n- n/a\n\n**Tested:**",
        );
        assert_eq!(described(&more).unwrap(), GOOD);
        let other = "## What\na\n### why:\nb\n**Approach**: c\n**What it isn't** is d\n# Tested\ne";
        assert_eq!(described(other).unwrap(), other);
        let code = GOOD
            .replace("- Start", "```\n# why:\n```\n- Start")
            .replace("**Why:**", "Why");
        assert!(described(&code).is_err());
    }

    #[test]
    fn the_skill_names_the_same_sections() {
        let heads = TEXT.lines().filter_map(|l| l.strip_prefix("    **"));
        let heads: Vec<_> = heads.filter_map(|l| Some(l.split_once(":**")?.0)).collect();
        assert_eq!(heads, SECTIONS.map(|s| s.0));
        let always = SECTIONS.iter().filter(|s| s.1).map(|s| s.0);
        let always: Vec<_> = always.collect();
        let (last, first) = always.split_last().unwrap();
        let said = format!("{} and {last} are always there", first.join(", "));
        assert!(TEXT.contains(&said), "{said}");
    }

    #[test]
    fn a_damaged_file_stays() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("1.json"), dir.path().join("2.json"));
        fs::write(&a, "{\"root\": \"/w\", \"tit").unwrap();
        fs::write(&b, "{\"root\": \"/w\", \"title\": \"x\"}").unwrap();
        let all = read_sends(dir.path());
        assert!(all[0].1.is_none() && all[1].1.as_ref().unwrap().title == "x");
        assert!(
            a.exists() && b.exists(),
            "nothing is taken away by reading it"
        );
        took_send(&a, false);
        took_send(&b, true);
        assert!(read_sends(dir.path()).is_empty() && dir.path().join("1.damaged").exists());
        assert!(!b.exists());
    }
}
