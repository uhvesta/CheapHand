//! The sessions of other machines as they were seen last, for the time that a machine is away.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use cheaphand_protocol::{SessionEntry, SessionList};
use serde_json::{Value, json};

fn dir(home: &Path) -> PathBuf {
    home.join("machines")
}

/// The name of a machine may have what the name of a file can't.
fn file(home: &Path, machine: &str) -> PathBuf {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.@".contains(c);
    let name: String = machine
        .chars()
        .map(|c| if plain(c) { c } else { '-' })
        .take(80)
        .collect();
    // Two that look alike by that stay apart.
    let sum = machine
        .bytes()
        .fold(5381_u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
    dir(home).join(format!("{name}-{sum:08x}.json"))
}

fn now() -> u64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH);
    t.unwrap_or_default().as_millis() as u64
}

/// Writes a file that only its user can read, whole or not at all.
pub(crate) fn write(at: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = at.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(d)?;
    }
    let new = at.with_extension(format!("new-{}", std::process::id()));
    let mut f = fs::File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?;
    f.write_all(text.as_bytes())?;
    drop(f);
    fs::rename(new, at)
}

/// Keeps a list as the server gave it, without the sessions of other programs: those are in the
/// trees and lists only where they are asked for.
pub(crate) fn keep(home: &Path, machine: &str, list: &Value) {
    let mut sessions = list["sessions"].clone();
    if let Some(all) = sessions.as_array_mut() {
        all.retain(|s| s["kept_by"].as_str().unwrap_or_default().is_empty());
    }
    let text = json!({"at": now(), "sessions": sessions}).to_string();
    // It is only for show, and there tomorrow if not today.
    let _ = write(&file(home, machine), &text);
}

/// Notes that the machine was there.
pub(crate) fn meet(home: &Path, machine: &str) {
    if !met(home, machine) {
        keep(home, machine, &json!({"sessions": []}));
    }
}

/// Whether it ever was.
pub(crate) fn met(home: &Path, machine: &str) -> bool {
    file(home, machine).exists()
}

/// What was kept, as old as it is by now, with nothing at work in it.
pub(crate) fn read(home: &Path, machine: &str) -> Vec<SessionEntry> {
    let text = fs::read(file(home, machine)).unwrap_or_default();
    let v: Value = serde_json::from_slice(&text).unwrap_or_default();
    let since = now().saturating_sub(v["at"].as_u64().unwrap_or_default());
    let list: SessionList = serde_json::from_value(v).unwrap_or_default();
    let mut all = list.sessions;
    for s in &mut all {
        s.ago += since;
        s.open = false;
    }
    all
}

/// Forgets a machine.
pub(crate) fn forget(home: &Path, machine: &str) {
    let _ = fs::remove_file(file(home, machine));
}

/// The machine that a session was last begun on, or nothing for this one.
pub(crate) fn last(home: &Path) -> String {
    let text = fs::read_to_string(dir(home).join("last"));
    text.unwrap_or_default().trim().to_owned()
}

pub(crate) fn keep_last(home: &Path, machine: &str) {
    if last(home) != machine {
        let _ = write(&dir(home).join("last"), machine);
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn a_list_is_there_the_next_time() {
        let d = tempfile::tempdir().unwrap();
        assert!(read(d.path(), "box").is_empty() && last(d.path()).is_empty());
        let list = json!({"sessions": [
            {"id": "a", "title": "Count", "ago": 1000},
            {"id": "b", "title": "Theirs", "kept_by": "Copilot CLI"},
        ]});
        for m in ["me@box", "ssh://me@box:22", "../../x"] {
            keep(d.path(), m, &list);
            let all = read(d.path(), m);
            assert_eq!((all.len(), all[0].title.as_str()), (1, "Count"));
            assert!(all[0].ago >= 1000);
        }
        let files: Vec<_> = fs::read_dir(d.path().join("machines")).unwrap().collect();
        assert_eq!(files.len(), 3, "{files:?}");
        let mode = files[0].as_ref().unwrap().metadata().unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
        // One that was there keeps its list, and one that has none was there as well.
        meet(d.path(), "me@box");
        assert_eq!(read(d.path(), "me@box").len(), 1);
        assert!(!met(d.path(), "new"));
        meet(d.path(), "new");
        assert!(met(d.path(), "new") && read(d.path(), "new").is_empty());
        forget(d.path(), "me@box");
        assert!(!met(d.path(), "me@box") && read(d.path(), "me@box").is_empty());
        keep_last(d.path(), "box");
        assert_eq!(last(d.path()), "box");
    }
}
