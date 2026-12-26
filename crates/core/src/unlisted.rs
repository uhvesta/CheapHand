//! Keeps cheaphand's sessions out of the list of Copilot CLI, which shows every session that its
//! runtime wrote, whichever program held it. It leaves out those whose first event names a session
//! that they were detached from, so that is what the first event of cheaphand's gets. The CLI still
//! opens one by its id.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::FileExt;
use std::path::Path;

use serde_json::Value;

use crate::config::Env;
use crate::elsewhere::{HIDDEN, OURS, kept_in, record_of};
use crate::json::Json;

/// More than the first event ever takes.
const FIRST: u64 = 256 * 1024;
const BEGINS: &str = r#"{"type":"session.start","data":{"#;
/// What says nothing, and gives its place to the mark: a runtime without it takes it for the same.
const NOTHING: [&str; 4] = [
    r#","remoteSteerable":false"#,
    r#","alreadyInUse":false"#,
    r#","contextTier":null"#,
    r#","reasoningEffort":null"#,
];
/// What the user's company settled for the models, which most often is nothing.
const SETTLED: &str = r#","managedModelControls":{"#;

/// Takes away what a company settled, if it settled nothing.
fn unsettle(line: &mut String) {
    let Some(from) = line.find(SETTLED) else {
        return;
    };
    let open = from + SETTLED.len() - 1;
    let Some(end) = line[open..].find('}').map(|n| open + n + 1) else {
        return;
    };
    let is_nothing = |v: &Value| matches!(v.as_str(), Some("none")) || *v == false || v.is_null();
    let all = serde_json::from_str::<Value>(&line[open..end]).ok();
    if all.is_some_and(|v| v.as_object().is_some_and(|m| m.values().all(is_nothing))) {
        line.replace_range(from..end, "");
    }
}

/// The first event with the mark, in as many bytes as before. `None` where it is marked already, or
/// isn't an event that is known, or has no room.
fn marked(line: &str) -> Option<String> {
    let rest = line.strip_prefix(BEGINS)?;
    if rest.contains(HIDDEN) {
        return None;
    }
    let mark = format!(r#""{HIDDEN}":"{OURS}","#);
    let mut rest = rest.to_owned();
    let fits = |rest: &str| BEGINS.len() + mark.len() + rest.len() <= line.len();
    unsettle(&mut rest);
    for nothing in NOTHING {
        if fits(&rest) {
            break;
        }
        rest = rest.replacen(nothing, "", 1);
    }
    if !fits(&rest) {
        return None;
    }
    let mut new = format!("{BEGINS}{mark}{}", rest.strip_suffix('}')?);
    new.push_str(&" ".repeat(line.len() - 1 - new.len()));
    new.push('}');
    let (was, is) = (read(line)?, read(&new)?);
    let same = |k: &str| was.at("data")[k] == is.at("data")[k];
    (same("sessionId") && same("context") && same("version") && was["id"] == is["id"])
        .then_some(new)
}

fn read(line: &str) -> Option<Value> {
    serde_json::from_str(line).ok()
}

/// Marks a session of cheaphand by the file with its events. The runtime may be adding to that file
/// meanwhile: nothing in it moves.
fn mark(events: &Path) -> Option<()> {
    let mut line = String::new();
    BufReader::with_capacity(4096, File::open(events).ok()?.take(FIRST))
        .read_line(&mut line)
        .ok()?;
    let new = marked(line.strip_suffix('\n')?)?;
    let file = File::options().write(true).open(events).ok()?;
    let used = file.metadata().and_then(|m| m.modified());
    file.write_all_at(new.as_bytes(), 0).ok()?;
    // That isn't a use of it.
    file.set_modified(used.ok()?).ok()
}

/// Keeps a session of cheaphand out of the list. That it can't be is no reason to say anything.
pub(crate) fn keep_out(env: &Env, session: &str) {
    mark(&kept_in(env).join(session).join("events.jsonl"));
}

/// Keeps those out that were made before, or by a program that ended too soon.
pub fn keep_all_out(env: &Env) {
    for e in fs::read_dir(kept_in(env)).into_iter().flatten().flatten() {
        let dir = e.path();
        let r = record_of(&dir).unwrap_or_default();
        // One that was gone on with in the CLI belongs in its list.
        let ours = |c: &Option<String>| c.as_deref() == Some(OURS);
        if ours(&r.client_name) && (r.last_client_name.is_none() || ours(&r.last_client_name)) {
            mark(&dir.join("events.jsonl"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = r#"{"type":"session.start","data":{"sessionId":"s","version":1,"producer":"copilot-agent","contextTier":null,"context":{"cwd":"/w/,\"remoteSteerable\":false"},"remoteSteerable":false,"alreadyInUse":false,"managedModelControls":{"model":"none","effort":"none","defaultsEnforced":false}},"id":"e","parentId":null}"#;

    #[test]
    fn the_first_event_is_marked_in_its_own_place() {
        let new = marked(LINE).unwrap();
        assert_eq!(new.len(), LINE.len());
        let v = read(&new).unwrap();
        assert_eq!(v["data"][HIDDEN], OURS);
        assert_eq!(v["data"]["context"], read(LINE).unwrap()["data"]["context"]);
        assert_eq!(v["data"]["alreadyInUse"], false, "only what has to go does");
        assert_eq!(marked(&new), None);
        // What a company settled stays.
        let settled = LINE.replace(r#""effort":"none""#, r#""effort":"high""#);
        let v = read(&marked(&settled).unwrap()).unwrap();
        assert_eq!(v["data"]["managedModelControls"]["effort"], "high");
        assert_eq!(v["data"][HIDDEN], OURS);
        // One without room stays as it is.
        let small = r#"{"type":"session.start","data":{"sessionId":"s","version":1},"id":"e"}"#;
        assert_eq!(marked(small), None);
    }

    #[test]
    fn only_cheaphands_own_are_marked() {
        let dir = tempfile::tempdir().unwrap();
        let env: Env = [("COPILOT_HOME".into(), dir.path().display().to_string())].into();
        let put = |id: &str, record: &str| {
            let at = dir.path().join("session-state").join(id);
            fs::create_dir_all(&at).unwrap();
            fs::write(
                at.join("events.jsonl"),
                format!("{LINE}\n{{\"type\":\"x\"}}\n"),
            )
            .unwrap();
            fs::write(at.join("workspace.yaml"), record).unwrap();
        };
        put("own", "client_name: cheaphand\n");
        put("cli", "client_name: github/cli\n");
        put(
            "went",
            "client_name: cheaphand\nlast_client_name: github/cli\n",
        );
        keep_all_out(&env);
        let has = |id: &str| {
            let at = dir
                .path()
                .join("session-state")
                .join(id)
                .join("events.jsonl");
            let text = fs::read_to_string(at).unwrap();
            assert!(text.ends_with("\n{\"type\":\"x\"}\n"));
            text.contains(HIDDEN)
        };
        assert_eq!([has("own"), has("cli"), has("went")], [true, false, false]);
    }
}
