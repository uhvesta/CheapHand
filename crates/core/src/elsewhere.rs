//! The sessions that Copilot CLI and others keep who use its runtime. They are only read: whoever
//! goes on with one goes on in a copy, since the CLI may have it open and writes to the same files.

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
/// What the CLI calls itself in its records, and what cheaphand does.
const CLI: &str = "github/cli";
pub(crate) const OURS: &str = "cheaphand";
/// The one format of its events that is known.
const FORMAT: u64 = 1;
/// What the first record of a session has that is in none of the CLI's lists.
pub(crate) const HIDDEN: &str = "detachedFromSpawningParentSessionId";
/// How much of the beginning is looked at, where the first message has to be found.
const FIRST: u64 = 4 * 1_048_576;

/// What a copy's agent is told, since the calls it sees there are of other tools.
pub(crate) const TOLD: &str = "This conversation was held in Copilot CLI until here, which has other tools and other instructions. Only those you have now count.";

/// A session of Copilot CLI, or of another program that has its runtime.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Foreign {
    pub id: String,
    /// The program that made it, by its name.
    pub by: String,
    pub cwd: PathBuf,
    /// The repository on GitHub that it was held in, as `OWNER/REPO`, if that is known.
    pub repo: String,
    pub title: String,
    pub used: u64,
    pub created: u64,
    /// Why it can't be gone on with, or empty.
    pub cant: String,
    /// What was said in it.
    pub file: PathBuf,
}

/// The part of `workspace.yaml` that says something here.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Record {
    cwd: Option<String>,
    pub name: Option<String>,
    summary: Option<String>,
    pub client_name: Option<String>,
    pub last_client_name: Option<String>,
    repository: Option<String>,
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

/// A program by the name that people know it by.
fn program(client: Option<&str>) -> String {
    match client {
        None | Some("" | CLI) => "Copilot CLI".to_owned(),
        Some(c) => match c.to_lowercase() {
            c if c.contains("vscode") || c.contains("vs-code") => "VS Code".to_owned(),
            c if c.starts_with("github") && c.contains("app") => "Copilot app".to_owned(),
            _ => c.strip_prefix("github/").unwrap_or(c).to_owned(),
        },
    }
}

/// The first event, if it is one that a session begins with, and the first thing the user said if
/// that is asked for.
fn beginning(file: &Path, said: bool) -> Option<(Value, String)> {
    let mut read = BufReader::new(File::open(file).ok()?.take(FIRST));
    let mut line = String::new();
    read.read_line(&mut line).ok()?;
    let v: Value = serde_json::from_str(&line).ok()?;
    if v.text("type") != "session.start" {
        return None;
    }
    let mut first = String::new();
    while said && first.is_empty() {
        line.clear();
        if read.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        if line.starts_with("{\"type\":\"user.message\"")
            && let Ok(v) = serde_json::from_str::<Value>(&line)
        {
            v.at("data").text("content").trim().clone_into(&mut first);
        }
    }
    Some((v, first))
}

/// Whether the user said anything in it, as far as its beginning tells.
pub(crate) fn has_words(events: &Path) -> bool {
    beginning(events, true).is_some_and(|(_, said)| !said.is_empty())
}

/// Its files: the folder that it has, or the one file that it is in, as in the CLI's first months,
/// and what was said in it.
fn files_of(all: &Path, id: &str) -> Option<(Option<PathBuf>, PathBuf)> {
    let dir = all.join(id);
    let events = dir.join("events.jsonl");
    if events.is_file() {
        return Some((Some(dir), events));
    }
    let alone = all.join(format!("{id}.jsonl"));
    alone.is_file().then_some((None, alone))
}

/// What the runtime keeps of a session beside what was said.
pub(crate) fn record_of(dir: &Path) -> Option<Record> {
    let text = fs::read_to_string(dir.join("workspace.yaml")).ok()?;
    serde_yaml_ng::from_str(&text).ok()
}

/// What is known of the one that is called `id`. `None` for one of cheaphand's, or that holds
/// nothing yet.
fn read(all: &Path, id: &str) -> Option<Foreign> {
    let (dir, file) = files_of(all, id)?;
    let meta = fs::metadata(&file).ok()?;
    if meta.len() == 0 {
        return None;
    }
    let written = meta.modified().ok();
    let written = written.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    // Without its record, or with a damaged one, there is still the conversation.
    let r = dir.and_then(|d| record_of(&d)).unwrap_or_default();
    if r.client_name.as_deref() == Some(OURS) {
        return None;
    }
    let time = |t: &Option<String>| t.as_deref().map_or(0, time_of);
    let title = [r.name, r.summary].into_iter().flatten();
    let title = title.map(|t| t.trim().to_owned()).find(|t| !t.is_empty());
    let mut f = Foreign {
        id: id.to_owned(),
        by: program(r.client_name.as_deref()),
        cwd: r.cwd.unwrap_or_default().into(),
        repo: r.repository.unwrap_or_default(),
        used: written.map_or_else(|| time(&r.updated_at), |t| t.as_millis() as u64),
        created: time(&r.created_at),
        file,
        ..Foreign::default()
    };
    let short = |t: &str| cheaphand_text::first_line(t.lines().next().unwrap_or_default(), 80);
    let Some((first, said)) = beginning(&f.file, title.is_none()) else {
        f.title = title.as_deref().map(short).unwrap_or_default();
        f.cant = CantCopy::Broken.to_string();
        return Some(f);
    };
    f.title = short(&title.unwrap_or(said));
    let d = first.at("data");
    // One that a program made for itself, which the CLI leaves out as well.
    if !d.text(HIDDEN).is_empty() {
        return None;
    }
    if f.cwd.as_os_str().is_empty() {
        f.cwd = d.at("context").text("cwd").into();
    }
    if f.created == 0 {
        f.created = time_of(d.text("startTime"));
    }
    // The CLI writes one as soon as it starts. It is worth nothing until something is said.
    if f.title.is_empty() && meta.len() < FIRST {
        return None;
    }
    if d.num("version") > FORMAT {
        f.cant = CantCopy::Newer(id.to_owned()).to_string();
    }
    Some(f)
}

static SEEN: Known<(Mark, Option<Mark>), Option<Foreign>> = Known::new();

/// The same, read anew only where its files changed. What can't be read may be a moment later.
fn seen(all: &Path, id: &str) -> Option<Foreign> {
    let (dir, file) = files_of(all, id)?;
    let record = dir.as_ref().map(|d| d.join("workspace.yaml"));
    let record = record.and_then(|r| Mark::of(&r));
    let has_record = record.is_some();
    let marks = Mark::of(&file).map(|m| (m, record));
    let seen = SEEN.get(&file, marks, || {
        let f = read(all, id);
        let whole = !has_record || dir.and_then(|d| record_of(&d)).is_some();
        let sure = whole && f.as_ref().is_none_or(|f| f.cant.is_empty());
        if sure { Ok(f) } else { Err(Box::new(f)) }
    });
    seen.unwrap_or_else(|f| *f)
}

/// The sessions of Copilot CLI and of others with its runtime, the latest first, also those that
/// can't be gone on with, each with the reason. Those that a session here went on with are left out
/// until they are written to again.
pub fn list_foreign(env: &Env, home: &Path, known: &[SessionInfo]) -> Vec<Foreign> {
    let (mut out, mut there) = (Vec::new(), 0);
    let all = kept_in(env);
    for e in fs::read_dir(&all).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let id = name.strip_suffix(".jsonl").unwrap_or(&name);
        if !is_name(id) || crate::store::session_dir(home, id).exists() {
            continue;
        }
        // What has both is one.
        if id != name && all.join(id).join("events.jsonl").exists() {
            continue;
        }
        out.extend(seen(&all, id));
        there += 1;
    }
    SEEN.keep(there, Path::exists);
    out.retain(|f| {
        let mut copies = known.iter().filter(|k| is_copy_of(k, &f.id));
        !copies.any(|k| k.created >= f.used)
    });
    out.sort_by_key(|f| std::cmp::Reverse(f.used));
    out
}

fn is_copy_of(s: &SessionInfo, id: &str) -> bool {
    s.origin.how == FROM_CLI && s.origin.from == id
}

/// Whether `id` is a session of another program and none of cheaphand's.
pub fn is_foreign(env: &Env, home: &Path, id: &str) -> bool {
    is_name(id) && load_session(home, id).is_none() && read(&kept_in(env), id).is_some()
}

/// Copies a session of Copilot CLI, and gives the id under which cheaphand has it from then on.
pub fn copy_foreign(env: &Env, home: &Path, id: &str) -> Result<String, CantCopy> {
    let none = || CantCopy::None(id.to_owned());
    if !is_name(id) {
        return Err(none());
    }
    let all = kept_in(env);
    let of = read(&all, id).ok_or_else(none)?;
    let (from, _) = files_of(&all, id).ok_or_else(none)?;
    let Some((first, _)) = beginning(&of.file, false) else {
        return Err(CantCopy::Broken);
    };
    if first.at("data").num("version") > FORMAT {
        return Err(CantCopy::Newer(id.to_owned()));
    }
    let new = uuid::Uuid::new_v4().to_string();
    let to = all.join(&new);
    let made = match &from {
        Some(from) => copy_dir(from, &to),
        None => make_dir(&to),
    };
    let copied = made
        .and_then(|()| copy_events(&of.file, &to, id, &new))
        .and_then(|(model, effort)| {
            put_record(from.as_deref(), &to, &of, &new)?;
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

fn make_dir(at: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(at)
}

/// Copies what goes with the conversation. The locks belong to whoever has the first one open, what
/// is still to be counted for GitHub counts once, and links could lead anywhere.
fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    make_dir(to)?;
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
    let mut read = BufReader::new(File::open(from)?);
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
                v["data"][HIDDEN] = OURS.into();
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

fn put_record(from: Option<&Path>, to: &Path, of: &Foreign, new: &str) -> io::Result<()> {
    let text = from.and_then(|f| fs::read_to_string(f.join("workspace.yaml")).ok());
    let known = |t: &String| serde_yaml_ng::from_str::<Record>(t).is_ok();
    // One that has none, or a damaged one, gets what is known.
    let text = text.filter(known).unwrap_or_else(|| {
        let cwd = serde_json::Value::from(of.cwd.display().to_string());
        format!("id: {}\ncwd: {cwd}\n", of.id)
    });
    let lines = text.lines().map(|l| match l.split_once(": ") {
        Some(("id", v)) if v.trim() == of.id => format!("id: {new}\n"),
        Some(("client_name" | "last_client_name", _)) => String::new(),
        _ => format!("{l}\n"),
    });
    let mut text = lines.collect::<String>() + &format!("client_name: {OURS}\n");
    // Without a name the runtime calls it after what is said in it next.
    if !text.lines().any(|l| l.starts_with("name:")) && !of.title.is_empty() {
        text.push_str(&format!("name: {}\n", Value::from(of.title.as_str())));
    }
    write_whole(&to.join("workspace.yaml"), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAMAGED: &str = r#"{"type":"session.model_change","data":{"newM"#;

    const START: &str = r#"{"type":"session.start","data":{"sessionId":"ID","version":1,"selectedModel":"m-1","reasoningEffort":"low","context":{"cwd":"/w"}},"id":"e1"}"#;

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
        assert_eq!(list_foreign(&env, &home, &[]), Vec::new());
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
        // Without a record that can be read there is still what was said, and an early one is a file.
        let said = r#"{"type":"user.message","data":{"content":"Why is it slow?\nReally."}}"#;
        make(&all, "bare", "id: [", &format!("{START}\n{said}\n"));
        fs::write(
            all.join("early.jsonl"),
            format!("{}\n{said}\n", START.replace("ID", "early")),
        )
        .unwrap();
        make(
            &all,
            "app",
            "id: ID\ncwd: /gone\nrepository: o/r\nclient_name: github/copilot-app\nname: From the app\n",
            &format!("{START}\n"),
        );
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

        let list = list_foreign(&env, &home, &[]);
        let mut names: Vec<_> = list
            .iter()
            .map(|f| (&*f.id, &*f.title, &*f.by, f.cant.get(..20).unwrap_or("")))
            .collect();
        names.sort_unstable();
        let cli = "Copilot CLI";
        assert_eq!(
            names,
            [
                ("a", "Fix it", cli, ""),
                ("app", "From the app", "Copilot app", ""),
                ("b", "Old", cli, ""),
                ("bare", "Why is it slow?", cli, ""),
                ("early", "Why is it slow?", cli, ""),
                ("newer", "Fix it", cli, "This session was mad"),
                ("no-json", "Fix it", cli, "The record of this s"),
            ]
        );
        let app = list.iter().find(|f| f.id == "app").unwrap();
        assert_eq!((&*app.repo, app.cwd.to_str()), ("o/r", Some("/gone")));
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
        assert!(events.contains(HIDDEN), "the CLI has its own in its list");
        let record = fs::read_to_string(to.join("workspace.yaml")).unwrap();
        assert!(record.starts_with(&format!("id: {new}\n")), "{record}");
        assert!(record.contains("  id: x\n") && !record.contains("github"));
        assert!(to.join("files/plan.md").exists());
        assert!(!to.join("inuse.12.lock").exists() && !to.join("files/link").exists());

        // It is the copy's now, until the CLI goes on with its own.
        let known = crate::store::list_sessions(&home);
        assert_eq!(list_foreign(&env, &home, &known).len(), 6);
        for id in ["bare", "early"] {
            let new = copy_foreign(&env, &home, id).unwrap();
            let to = all.join(&new);
            let record = fs::read_to_string(to.join("workspace.yaml")).unwrap();
            assert_eq!(
                record,
                format!(
                    "id: {new}\ncwd: \"/w\"\nclient_name: cheaphand\nname: \"Why is it slow?\"\n"
                )
            );
            let events = fs::read_to_string(to.join("events.jsonl")).unwrap();
            assert!(events.contains(&new) && events.contains("slow"), "{events}");
            assert_eq!(load_session(&home, &new).unwrap().cwd, Path::new("/w"));
            fs::remove_dir_all(&to).unwrap();
        }
        for (id, why) in [
            ("newer", "newer"),
            ("no-json", "can't be read"),
            ("../a", "no session"),
        ] {
            let e = copy_foreign(&env, &home, id).unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
        }
        fs::remove_dir_all(&to).unwrap();
        assert_eq!(all_of(&all), before);
    }
}
