//! What Copilot CLI has in its own list, which shows every session that its runtime wrote,
//! whichever program held it. The user's sessions are to be there, and those that cheaphand makes
//! for itself are not. The CLI leaves out those whose first event names a session that they were
//! detached from, so that is what the first event of these gets, and of all of them if the user wants
//! none there. The CLI still opens one by its id.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::FileExt;
use std::path::Path;

use serde_json::Value;

use crate::config::{Config, Env};
use crate::elsewhere::{FROM_CLI, HIDDEN, OURS, has_words, kept_in, record_of};
use crate::json::Json;
use crate::store::{HANDED, SessionInfo, left_for, list_sessions, load_session, session_dir};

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
/// The CLI's own note beside the events that it saw the mark, by which it goes from then on.
const NOTED: &str = ".detached";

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

fn mark_of() -> String {
    format!(r#""{HIDDEN}":"{OURS}","#)
}

/// `new` in as many bytes as `line` has, if it says the same.
fn in_place(line: &str, new: &str) -> Option<String> {
    let mut new = new.strip_suffix('}')?.trim_end().to_owned();
    let room = (line.len() - 1).checked_sub(new.len())?;
    new.push_str(&" ".repeat(room));
    new.push('}');
    let (was, is) = (read(line)?, read(&new)?);
    let same = |k: &str| was.at("data")[k] == is.at("data")[k];
    (same("sessionId") && same("context") && same("version") && was["id"] == is["id"])
        .then_some(new)
}

/// The first event with the mark, in as many bytes as before. `None` where it is marked already, or
/// isn't an event that is known, or has no room.
fn marked(line: &str) -> Option<String> {
    let rest = line.strip_prefix(BEGINS)?;
    if rest.contains(HIDDEN) {
        return None;
    }
    let mark = mark_of();
    // Where the mark was before, there are blanks at the end.
    let mut rest = format!("{}}}", rest.strip_suffix('}')?.trim_end());
    let fits = |rest: &str| BEGINS.len() + mark.len() + rest.len() <= line.len();
    if !fits(&rest) {
        unsettle(&mut rest);
    }
    for nothing in NOTHING {
        if fits(&rest) {
            break;
        }
        rest = rest.replacen(nothing, "", 1);
    }
    in_place(line, &format!("{BEGINS}{mark}{rest}"))
}

/// The first event without cheaphand's mark, in as many bytes. `None` where it has none, or
/// that of somebody else.
fn unmarked(line: &str) -> Option<String> {
    let mark = mark_of();
    // In a copy of one of the CLI's it is behind the rest.
    let last = format!(",{}", mark.trim_end_matches(','));
    let mark = [mark, last].into_iter().find(|m| line.contains(m))?;
    in_place(line, &line.replacen(&mark, "", 1))
}

fn read(line: &str) -> Option<Value> {
    serde_json::from_str(line).ok()
}

/// Changes the first event in the file with the events. The runtime may be adding to that file
/// meanwhile: nothing in it moves. Gives the first event as it is then.
fn change(events: &Path, how: impl FnOnce(&str) -> Option<String>) -> Option<String> {
    let mut line = String::new();
    BufReader::with_capacity(4096, File::open(events).ok()?.take(FIRST))
        .read_line(&mut line)
        .ok()?;
    let line = line.strip_suffix('\n')?;
    let Some(new) = how(line) else {
        return Some(line.to_owned());
    };
    let file = File::options().write(true).open(events).ok()?;
    let used = file.metadata().and_then(|m| m.modified());
    file.write_all_at(new.as_bytes(), 0).ok()?;
    // That isn't a use of it.
    let _ = file.set_modified(used.ok()?);
    Some(new)
}

fn hide(dir: &Path) {
    change(&dir.join("events.jsonl"), marked);
}

fn show(dir: &Path) {
    let first = change(&dir.join("events.jsonl"), unmarked);
    if first.is_some_and(|l| !l.contains(HIDDEN)) {
        let _ = fs::remove_file(dir.join(NOTED));
    }
}

/// Keeps a session that cheaphand made for itself out of the list. That it can't be is no reason
/// to say anything.
pub(crate) fn keep_out(env: &Env, session: &str) {
    hide(&kept_in(env).join(session));
}

/// Whether the user wants their sessions in the list of Copilot CLI.
fn wants(env: &Env, home: &Path) -> bool {
    let mut env = env.clone();
    env.insert("CHEAPHAND_HOME".to_owned(), home.display().to_string());
    // With settings that can't be read nothing is hidden that the user may look for.
    Config::load(&env).map_or(true, |c| c.copilot_list)
}

/// Whether this is a session of the user's, and none that an agent handed something off to or that
/// stands beside another.
fn is_users(s: &SessionInfo) -> bool {
    s.origin.how != HANDED && !s.origin.is_beside()
}

/// Has a session at work in the list or not, as it should be. The one that a rewind left for it goes.
pub(crate) fn settle(env: &Env, home: &Path, session: &str) {
    let all = kept_in(env);
    match load_session(home, session).filter(is_users) {
        Some(s) if wants(env, home) => {
            show(&all.join(session));
            if s.origin.how == "rewind" && !s.origin.from.is_empty() {
                hide(&all.join(&s.origin.from));
            }
        }
        _ => hide(&all.join(session)),
    }
}

/// The same for all sessions there are, also those of before, and of a program that ended too soon.
pub fn settle_all(env: &Env, home: &Path) {
    let known = list_sessions(home);
    let left = left_for(&known);
    let users: HashSet<&str> = { known.iter() }
        .filter(|s| is_users(s) && !left.contains_key(s.id.as_str()))
        // A copy of one of the CLI's stands for it once something was said in it.
        .filter(|s| s.origin.how != FROM_CLI || s.used > s.created)
        .map(|s| s.id.as_str())
        .collect();
    let wants = wants(env, home);
    for e in fs::read_dir(kept_in(env)).into_iter().flatten().flatten() {
        let (dir, id) = (e.path(), e.file_name());
        let r = record_of(&dir).unwrap_or_default();
        let ours = |c: &Option<String>| c.as_deref() == Some(OURS);
        // What another folder of cheaphand's has is seen to by the server there.
        if !ours(&r.client_name) || !session_dir(home, &id.to_string_lossy()).is_dir() {
            continue;
        }
        let users = id.to_str().is_some_and(|id| users.contains(id));
        if users && wants && has_words(&dir.join("events.jsonl")) {
            show(&dir);
        // One that was gone on with in the CLI belongs in its list.
        } else if r.last_client_name.is_none() || ours(&r.last_client_name) {
            hide(&dir);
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
        // It goes as it came, and finds its place again.
        let back = unmarked(&new).unwrap();
        assert_eq!(back.len(), LINE.len());
        assert!(read(&back).unwrap()["data"][HIDDEN].is_null());
        assert_eq!(unmarked(&back), None);
        assert_eq!(marked(&back).as_deref(), Some(&*new));
        let last = LINE.replace(
            r#"}},"id""#,
            r#"},"detachedFromSpawningParentSessionId":"cheaphand"},"id""#,
        );
        assert!(read(&last).unwrap()["data"][HIDDEN] == OURS);
        let back = unmarked(&last).unwrap();
        assert!(read(&back).unwrap()["data"][HIDDEN].is_null());
        // Another's stays.
        let others = new.replace(r#"":"cheaphand""#, r#"":"other-one""#);
        assert_eq!(unmarked(&others), None);
        // One without room stays as it is.
        let small = r#"{"type":"session.start","data":{"sessionId":"s","version":1},"id":"e"}"#;
        assert_eq!(marked(small), None);
    }

    #[test]
    fn the_clis_list_has_the_users_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let at = |p: &str| dir.path().join(p);
        let env: Env = [
            ("COPILOT_HOME".into(), at("copilot").display().to_string()),
            ("CHEAPHAND_HOME".into(), at("home").display().to_string()),
        ]
        .into();
        let home = at("home");
        const SAID: &str = "{\"type\":\"user.message\",\"data\":{\"content\":\"hi\"}}\n";
        let events = |id: &str| at("copilot/session-state").join(id).join("events.jsonl");
        let put = |id: &str, how: Option<&str>, record: &str, rest: &str| {
            fs::create_dir_all(events(id).parent().unwrap()).unwrap();
            fs::write(events(id), format!("{}\n{rest}", marked(LINE).unwrap())).unwrap();
            fs::write(events(id).with_file_name(NOTED), "").unwrap();
            fs::write(events(id).with_file_name("workspace.yaml"), record).unwrap();
            if let Some(how) = how {
                let mut s = SessionInfo {
                    id: id.into(),
                    ..SessionInfo::default()
                };
                s.origin.how = how.into();
                s.origin.from = "left".into();
                crate::store::save_session(&home, &s).unwrap();
            }
        };
        let own = "client_name: cheaphand\n";
        put("own", Some(""), own, SAID);
        put("left", Some(""), own, SAID);
        put("again", Some("rewind"), own, SAID);
        put("handed", Some(HANDED), own, SAID);
        put("side", Some("side"), own, SAID);
        put("empty", Some(""), own, "");
        put("helper", None, own, SAID);
        fs::create_dir_all(session_dir(&home, "helper")).unwrap();
        put("other home", None, own, SAID);
        show(&at("copilot/session-state/other home"));
        let went = "client_name: cheaphand\nlast_client_name: github/cli\n";
        put("went", Some(""), went, SAID);
        put("cli", None, "client_name: github/cli\n", SAID);
        let all = [
            "own",
            "left",
            "again",
            "handed",
            "side",
            "empty",
            "helper",
            "went",
            "cli",
            "other home",
        ];
        let old = fs::metadata(events("own")).unwrap().modified().unwrap();
        let listed = || {
            all.into_iter()
                .filter(|id| {
                    let text = fs::read_to_string(events(id)).unwrap();
                    assert_eq!(text.find('\n'), Some(LINE.len()), "nothing moved");
                    let shows = !text.contains(HIDDEN);
                    assert!(!shows || !events(id).with_file_name(NOTED).exists());
                    shows
                })
                .collect::<Vec<_>>()
        };
        settle_all(&env, &home);
        assert_eq!(listed(), ["own", "again", "went", "other home"]);
        assert_eq!(
            fs::metadata(events("own")).unwrap().modified().unwrap(),
            old
        );

        fs::write(at("home/config.json"), r#"{"copilot_list": false}"#).unwrap();
        settle_all(&env, &home);
        assert_eq!(listed(), ["went", "other home"]);
        settle(&env, &home, "own");
        assert_eq!(listed(), ["went", "other home"]);

        // While one is at work it is seen to by itself.
        fs::write(at("home/config.json"), "{}").unwrap();
        settle(&env, &home, "own");
        settle(&env, &home, "handed");
        settle(&env, &home, "helper");
        assert_eq!(listed(), ["own", "went", "other home"]);
        settle(&env, &home, "left");
        settle(&env, &home, "again");
        assert_eq!(listed(), ["own", "again", "went", "other home"]);
    }
}
