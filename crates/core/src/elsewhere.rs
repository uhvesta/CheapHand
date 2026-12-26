//! The sessions that Copilot CLI keeps. They are only read: whoever goes on with one goes on in a
//! copy, since the CLI may have it open and writes to the same files.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use cheaphand_protocol::LONG;
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

use crate::config::{Env, write_whole};
use crate::json::Json;
use crate::store::{Known, Mark, Origin, SessionInfo, load_session, now_ms, save_session, time_of};

/// How a session came to be that goes on with one of Copilot CLI's.
pub const FROM_CLI: &str = "copilot";
/// What the CLI calls itself in its records.
const CLI: &str = "github/cli";
/// The one format of its events that is known.
const FORMAT: u64 = 1;
/// The longest first line that is looked at.
const FIRST: u64 = 1_048_576;

/// What a copy's agent is told, since the calls it sees there are of other tools.
pub(crate) const TOLD: &str = "This conversation was held in Copilot CLI until here, which has other tools and other instructions. Only those you have now count.";

/// A session of Copilot CLI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Foreign {
    pub id: String,
    pub cwd: PathBuf,
    pub title: String,
    pub used: u64,
    pub created: u64,
}

/// The part of `workspace.yaml` that says something here.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Record {
    cwd: Option<String>,
    name: Option<String>,
    summary: Option<String>,
    client_name: Option<String>,
    created_at: Option<String>,
    updated_at: Option<String>,
}

/// Why one can't be gone on with.
#[derive(Debug, Error)]
pub enum CantCopy {
    #[error("There is no session {0}.")]
    None(String),
    #[error(
        "This session was made by a newer Copilot CLI than cheaphand knows. `copilot --resume={0}` opens it."
    )]
    Newer(String),
    #[error("The record of this session of Copilot CLI can't be read.")]
    Broken,
    #[error("The session of Copilot CLI can't be copied: {0}.")]
    Io(#[from] io::Error),
}

/// Where the Copilot runtime, and so the CLI too, keeps its sessions.
pub(crate) fn kept_in(env: &Env) -> PathBuf {
    let own = env.get("COPILOT_HOME").filter(|h| !h.is_empty());
    let home = own.map(PathBuf::from).unwrap_or_else(|| {
        let user = env.get("HOME").map(String::as_str).unwrap_or("/");
        Path::new(user).join(".copilot")
    });
    home.join("session-state")
}

fn is_name(id: &str) -> bool {
    !id.is_empty() && !id.contains(['/', '\0']) && !id.starts_with('.')
}

/// The first event, if it is one that a session begins with.
fn first_event(dir: &Path) -> Result<Value, CantCopy> {
    let mut line = Vec::new();
    let f = File::open(dir.join("events.jsonl")).map_err(unread)?;
    let mut f = BufReader::new(f.take(FIRST));
    f.read_until(b'\n', &mut line).map_err(unread)?;
    let v: Value = serde_json::from_slice(&line).map_err(|_| CantCopy::Broken)?;
    let first = v.text("type") == "session.start";
    first.then_some(v).ok_or(CantCopy::Broken)
}

/// A file that is missing or no text stays so. Anything else may pass.
fn unread(e: io::Error) -> CantCopy {
    match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::InvalidData => CantCopy::Broken,
        _ => CantCopy::Io(e),
    }
}

/// What is known of the one in `dir`. `None` for one that isn't the CLI's or holds nothing yet.
fn read(dir: &Path) -> Option<Result<Foreign, CantCopy>> {
    let id = dir.file_name()?.to_string_lossy().into_owned();
    let events = fs::metadata(dir.join("events.jsonl")).ok()?;
    let text = match fs::read_to_string(dir.join("workspace.yaml")) {
        Ok(text) => text,
        Err(e) => return Some(Err(unread(e))),
    };
    let Ok(r) = serde_yaml_ng::from_str::<Record>(&text) else {
        return Some(Err(CantCopy::Broken));
    };
    if r.client_name.as_deref().is_some_and(|c| c != CLI) {
        return None;
    }
    let first = match first_event(dir) {
        Ok(first) => first,
        Err(e) => return Some(Err(e)),
    };
    if first.at("data").num("version") > FORMAT {
        return Some(Err(CantCopy::Newer(id)));
    }
    let time = |t: &Option<String>| t.as_deref().map_or(0, time_of);
    let written = events.modified().ok();
    let written = written.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    let title = [r.name, r.summary].into_iter().flatten();
    let title =
        title.map(|t| cheaphand_text::first_line(t.trim().lines().next().unwrap_or_default(), 80));
    let cwd = r.cwd.unwrap_or_default();
    let cwd = if cwd.is_empty() {
        first.at("data").at("context").text("cwd").to_owned()
    } else {
        cwd
    };
    Some(Ok(Foreign {
        id,
        cwd: cwd.into(),
        title: title
            .into_iter()
            .find(|t| !t.is_empty())
            .unwrap_or_default(),
        used: written.map_or_else(|| time(&r.updated_at), |t| t.as_millis() as u64),
        created: time(&r.created_at),
    }))
}

static SEEN: Known<(Mark, Mark), Seen> = Known::new();

/// What a list says of one: `None` for one that it leaves out, and nothing in it for one that can't be
/// read.
type Seen = Option<Option<Foreign>>;

fn seen(dir: &Path) -> Seen {
    let mark = |f: &str| Mark::of(&dir.join(f));
    let marks = mark("workspace.yaml").zip(mark("events.jsonl"));
    let seen = SEEN.get(dir, marks, || match read(dir) {
        Some(Err(CantCopy::Io(e))) => Err(e),
        read => Ok(read.map(Result::ok)),
    });
    seen.unwrap_or(Some(None))
}

/// The sessions of Copilot CLI, the latest first, and how many there are that can't be read. Those
/// that a session here went on with are left out until the CLI writes to them again.
pub fn list_foreign(env: &Env, home: &Path, known: &[SessionInfo]) -> (Vec<Foreign>, usize) {
    let (mut out, mut lost) = (Vec::new(), 0);
    let dirs = fs::read_dir(kept_in(env)).into_iter().flatten().flatten();
    let dirs: HashSet<_> = dirs.map(|e| e.path()).collect();
    SEEN.keep(dirs.len(), |d| dirs.contains(d));
    for d in &dirs {
        let id = d.file_name().unwrap_or_default().to_string_lossy();
        if !is_name(&id) || crate::store::session_dir(home, &id).exists() {
            continue;
        }
        match seen(d) {
            Some(Some(f)) => out.push(f),
            Some(None) => lost += 1,
            None => {}
        }
    }
    out.retain(|f| {
        let mut copies = known.iter().filter(|k| is_copy_of(k, &f.id));
        !copies.any(|k| k.created >= f.used)
    });
    out.sort_by(|a, b| (b.used, &a.id).cmp(&(a.used, &b.id)));
    (out, lost)
}

fn is_copy_of(s: &SessionInfo, id: &str) -> bool {
    s.origin.how == FROM_CLI && s.origin.from == id
}

/// Whether `id` is a session of Copilot CLI and none of cheaphand's.
pub fn is_foreign(env: &Env, home: &Path, id: &str) -> bool {
    is_name(id) && load_session(home, id).is_none() && read(&kept_in(env).join(id)).is_some()
}

/// Copies a session of Copilot CLI, and gives the id under which cheaphand has it from then on.
pub fn copy_foreign(env: &Env, home: &Path, id: &str) -> Result<String, CantCopy> {
    let none = || CantCopy::None(id.to_owned());
    if !is_name(id) {
        return Err(none());
    }
    let all = kept_in(env);
    let from = all.join(id);
    let of = read(&from).ok_or_else(none)??;
    let new = uuid::Uuid::new_v4().to_string();
    let to = all.join(&new);
    let copied = copy_dir(&from, &to)
        .and_then(|()| copy_events(&from, &to, id, &new))
        .and_then(|(model, effort)| {
            put_record(&from, &to, id, &new)?;
            save_session(
                home,
                &SessionInfo {
                    id: new.clone(),
                    cwd: of.cwd,
                    title: of.title,
                    model,
                    effort,
                    used: now_ms(),
                    created: now_ms(),
                    origin: Origin {
                        from: id.to_owned(),
                        how: FROM_CLI.to_owned(),
                        ..crate::store::Origin::default()
                    },
                    ..SessionInfo::default()
                },
            )
        });
    if let Err(e) = copied {
        // It was made here a moment ago.
        let _ = fs::remove_dir_all(&to);
        return Err(e.into());
    }
    Ok(new)
}

/// Copies what goes with the conversation. The locks belong to whoever has the first one open, what
/// is still to be counted for GitHub counts once, and links could lead anywhere.
fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let (kind, name) = (e.file_type()?, e.file_name());
        let named = name.to_string_lossy();
        let not = [
            "events.jsonl",
            "workspace.yaml",
            ".lock",
            ".hold",
            "-survival-pending.json",
        ];
        let not = not.iter().any(|n| named.ends_with(n));
        if kind.is_dir() {
            copy_dir(&e.path(), &to.join(&name))?;
        } else if kind.is_file() && !not {
            match fs::copy(e.path(), to.join(&name)) {
                // It was taken away meanwhile.
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                r => drop(r?),
            }
        }
    }
    Ok(())
}

/// Copies the conversation up to its last whole line, under its new id. Gives the model and the
/// effort that it was held with at the end.
fn copy_events(from: &Path, to: &Path, id: &str, new: &str) -> io::Result<(String, String)> {
    let mut read = BufReader::new(File::open(from.join("events.jsonl"))?);
    let mut out = BufWriter::new(
        File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(to.join("events.jsonl"))?,
    );
    let (mut line, mut first) = (Vec::new(), true);
    let (mut model, mut effort, mut long) = (String::new(), String::new(), false);
    while read.read_until(b'\n', &mut line)? > 0 {
        if line.last() != Some(&b'\n') {
            // It is being written.
            break;
        }
        let kind = |k: &str| line.starts_with(format!("{{\"type\":\"{k}\"").as_bytes());
        if first || kind("session.model_change") || kind("session.resume") {
            let mut v = match serde_json::from_slice(&line) {
                Err(e) if first => return Err(e.into()),
                // The runtime passes over a damaged line too.
                v => v.unwrap_or(Value::Null),
            };
            let d = v.at("data");
            let new_model = [d.text("newModel"), d.text("selectedModel")].concat();
            if !new_model.is_empty() {
                if model != new_model || !d.text("reasoningEffort").is_empty() {
                    d.text("reasoningEffort").clone_into(&mut effort);
                }
                model = new_model;
                long = d.text("contextTier") == "long_context";
            }
            if first && d.text("sessionId") == id {
                v["data"]["sessionId"] = new.into();
                line = serde_json::to_vec(&v)?;
                line.push(b'\n');
            }
        }
        first = false;
        out.write_all(&line)?;
        line.clear();
    }
    out.flush()?;
    if long {
        model.push_str(LONG);
    }
    Ok((model, effort))
}

fn put_record(from: &Path, to: &Path, id: &str, new: &str) -> io::Result<()> {
    let text = fs::read_to_string(from.join("workspace.yaml"))?;
    let lines = text.lines().map(|l| match l.split_once(": ") {
        Some(("id", v)) if v.trim() == id => format!("id: {new}\n"),
        Some(("client_name" | "last_client_name", _)) => String::new(),
        _ => format!("{l}\n"),
    });
    let text = lines.collect::<String>() + "client_name: cheaphand\n";
    write_whole(&to.join("workspace.yaml"), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: &str = r#"{"type":"session.start","data":{"sessionId":"ID","version":1,"selectedModel":"m-1","reasoningEffort":"low","context":{"cwd":"/w"}},"id":"e1"}"#;

    const DAMAGED: &str = r#"{"type":"session.model_change","data":{"newM"#;

    fn make(all: &Path, id: &str, record: &str, events: &str) {
        let d = all.join(id);
        fs::create_dir_all(d.join("files")).unwrap();
        fs::write(d.join("workspace.yaml"), record.replace("ID", id)).unwrap();
        fs::write(d.join("events.jsonl"), events.replace("ID", id)).unwrap();
    }

    /// Everything that is in a folder, by path.
    fn all_of(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        for e in fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                out.extend(all_of(&p));
            }
            out.push((p.clone(), fs::read(&p).unwrap_or_default()));
        }
        out.sort();
        out
    }

    #[test]
    fn the_sessions_of_the_cli_are_found_and_copied_and_never_touched() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let all = t.path().join("copilot/session-state");
        let env = Env::from([(
            "COPILOT_HOME".to_owned(),
            t.path().join("copilot").display().to_string(),
        )]);
        assert_eq!(list_foreign(&env, &home, &[]), (Vec::new(), 0));
        let record = "id: ID\ncwd: /w\nclient_name: github/cli\nlast_client_name: github/cli\nname: |-\n  Fix it\n\n  id: x\ncreated_at: 2026-12-25T09:42:15.048Z\n";
        let change = r#"{"type":"session.model_change","data":{"previousModel":"m-1","newModel":"m-2","reasoningEffort":"high"},"id":"e2"}"#;
        make(
            &all,
            "a",
            record,
            &format!("{START}\n{change}\n{DAMAGED}\n{{\"type\":\"user.mes"),
        );
        fs::write(all.join("a/inuse.12.lock"), "12").unwrap();
        fs::write(all.join("a/files/plan.md"), "# Plan").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", all.join("a/files/link")).unwrap();
        // An older one, which doesn't say whose it is.
        make(
            &all,
            "b",
            "id: ID\ncwd: /w\nsummary: Old\n",
            &format!("{START}\n"),
        );
        make(
            &all,
            "ours",
            "id: ID\nclient_name: cheaphand\n",
            &format!("{START}\n"),
        );
        make(&all, "bad", "id: [", &format!("{START}\n"));
        make(
            &all,
            "newer",
            record,
            &START.replace("\"version\":1", "\"version\":2"),
        );
        make(&all, "no-json", record, "\n");
        fs::create_dir_all(all.join("empty")).unwrap();
        fs::create_dir_all(all.join(".locks")).unwrap();
        let before = all_of(&all);

        let (list, lost) = list_foreign(&env, &home, &[]);
        let mut names: Vec<_> = list.iter().map(|f| (&*f.id, &*f.title)).collect();
        names.sort_unstable();
        assert_eq!((names, lost), (vec![("a", "Fix it"), ("b", "Old")], 3));
        assert!(is_foreign(&env, &home, "a") && !is_foreign(&env, &home, "ours"));

        let new = copy_foreign(&env, &home, "a").unwrap();
        let s = load_session(&home, &new).unwrap();
        assert_eq!(
            (&*s.model, &*s.effort, &*s.title),
            ("m-2", "high", "Fix it")
        );
        assert_eq!((&*s.origin.from, &*s.origin.how), ("a", FROM_CLI));
        let to = all.join(&new);
        let events = fs::read_to_string(to.join("events.jsonl")).unwrap();
        assert!(
            events.contains(&new) && !events.contains("\"a\""),
            "{events}"
        );
        assert_eq!(events.lines().count(), 3);
        let record = fs::read_to_string(to.join("workspace.yaml")).unwrap();
        assert!(record.starts_with(&format!("id: {new}\n")), "{record}");
        assert!(record.contains("  id: x\n") && !record.contains("github"));
        assert!(to.join("files/plan.md").exists());
        assert!(!to.join("inuse.12.lock").exists() && !to.join("files/link").exists());

        // It is the copy's now, until the CLI goes on with its own.
        let known = crate::store::list_sessions(&home);
        assert_eq!(list_foreign(&env, &home, &known).0.len(), 1);
        for (id, why) in [
            ("newer", "newer"),
            ("bad", "can't be read"),
            ("../a", "no session"),
        ] {
            let e = copy_foreign(&env, &home, id).unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
        }
        fs::remove_dir_all(&to).unwrap();
        assert_eq!(all_of(&all), before);
    }
}
