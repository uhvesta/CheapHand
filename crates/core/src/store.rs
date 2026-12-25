//! cheaphand's own record of its sessions, one folder each under `sessions/`. The runtime keeps the
//! conversations; this says which are cheaphand's, and where each ran.

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cheaphand_protocol::{About, AgentMode, Permissions};
use serde::{Deserialize, Serialize};

use crate::config::write_whole;

/// How a session came from another one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Origin {
    /// The session it came from, or empty.
    pub from: String,
    /// `fork`, `rewind`, `agent` for one that the agent of that session started, or `side` or
    /// `intent` for a chat beside it.
    pub how: String,
    /// The message it stops before, or empty for all of them.
    pub at: String,
}

impl Origin {
    /// Whether it is a chat beside a session, which is in no list of them.
    pub fn is_beside(&self) -> bool {
        matches!(self.how.as_str(), "side" | "intent")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionInfo {
    #[serde(skip)]
    pub id: String,
    pub cwd: PathBuf,
    pub title: String,
    pub model: String,
    pub effort: String,
    pub mode: AgentMode,
    pub permissions: Option<Permissions>,
    /// What it worked toward, if that wasn't reached.
    pub goal: String,
    /// The named agent whose instructions it follows.
    pub agent: String,
    /// The profile it keeps; empty in one from before there were any.
    pub profile: String,
    /// When it was last used, in milliseconds of Unix time.
    pub used: u64,
    /// When it was begun; 0 in one from before that was written down.
    pub created: u64,
    /// The user gave it its title.
    pub named: bool,
    /// What its agent is to hear with the first message, while none was sent.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub hears: String,
    #[serde(flatten)]
    pub origin: Origin,
}

/// Now, in milliseconds of Unix time.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// A time as the web writes it, in milliseconds of Unix time, or 0 for anything else.
pub fn time_of(text: &str) -> u64 {
    let t = text.parse::<jiff::Timestamp>();
    t.map_or(0, |t| t.as_millisecond().max(0) as u64)
}

pub fn session_dir(home: &Path, id: &str) -> PathBuf {
    home.join("sessions").join(id)
}

pub(crate) fn save_session(home: &Path, s: &SessionInfo) -> io::Result<()> {
    let dir = session_dir(home, &s.id);
    fs::create_dir_all(&dir)?;
    write_whole(&dir.join("session.json"), &serde_json::to_string(s)?)
}

pub fn load_session(home: &Path, id: &str) -> Option<SessionInfo> {
    // An id is a name in that folder and never a way out of it.
    if id.is_empty() || id.contains(['/', '\0']) || id.starts_with('.') {
        return None;
    }
    let text = fs::read_to_string(session_dir(home, id).join("session.json")).ok()?;
    let s: SessionInfo = serde_json::from_str(&text).ok()?;
    Some(SessionInfo {
        id: id.to_owned(),
        ..s
    })
}

/// What its owner keeps about a session, in a file of its own: the session writes the other one.
pub fn load_about(home: &Path, id: &str) -> About {
    if id.is_empty() || id.contains(['/', '\0']) || id.starts_with('.') {
        return About::default();
    }
    let text = fs::read_to_string(session_dir(home, id).join("about.json"));
    let read = text.ok().and_then(|t| serde_json::from_str(&t).ok());
    read.unwrap_or_default()
}

pub fn save_about(home: &Path, id: &str, about: &About) -> io::Result<()> {
    let dir = session_dir(home, id);
    fs::create_dir_all(&dir)?;
    write_whole(&dir.join("about.json"), &serde_json::to_string(about)?)
}

/// Every session, the latest first, without the chats beside them.
pub fn list_sessions(home: &Path) -> Vec<SessionInfo> {
    let mut all = all_sessions(home);
    all.retain(|s| !s.origin.is_beside());
    all
}

/// The chats beside sessions, the latest first.
pub fn sessions_beside(home: &Path) -> Vec<SessionInfo> {
    let mut all = all_sessions(home);
    all.retain(|s| s.origin.is_beside());
    all
}

fn all_sessions(home: &Path) -> Vec<SessionInfo> {
    let names = fs::read_dir(home.join("sessions"))
        .into_iter()
        .flatten()
        .flatten();
    let mut out: Vec<_> = names
        .filter_map(|e| load_session(home, &e.file_name().to_string_lossy()))
        .collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.used));
    out
}

/// Forgets a session. The runtime's own record of it is another matter.
pub(crate) fn forget_session(home: &Path, id: &str) -> io::Result<()> {
    if load_session(home, id).is_none() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "there is none"));
    }
    fs::remove_dir_all(session_dir(home, id))
}

/// Where the program `name` writes what goes wrong: `server` or `runtime`.
pub fn log_path(home: &Path, name: &str) -> PathBuf {
    home.join("logs").join(format!("{name}.log"))
}

/// Most of a log that is kept.
const MOST_LOG: u64 = 1_048_576;
/// How long the whole output of a command stays after it was too long for the model.
const OUTPUT_STAYS: Duration = Duration::from_secs(14 * 86_400);

/// Opens a log to add to. One that has grown long is put aside first.
pub fn open_log(home: &Path, name: &str) -> io::Result<File> {
    let path = log_path(home, name);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    if fs::metadata(&path).is_ok_and(|m| m.len() > MOST_LOG) {
        fs::rename(&path, path.with_extension("log.old"))?;
    }
    File::options()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)
}

/// Removes the output that commands left behind weeks ago.
pub fn sweep_output(home: &Path) {
    let dirs = fs::read_dir(home.join("sessions"))
        .into_iter()
        .flatten()
        .flatten();
    for f in dirs
        .filter_map(|d| fs::read_dir(d.path()).ok())
        .flatten()
        .flatten()
    {
        let old = f
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e > OUTPUT_STAYS));
        if old && f.file_name().to_string_lossy().starts_with("output-") {
            let _ = fs::remove_file(f.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_are_listed_with_the_latest_first() {
        let t = tempfile::tempdir().unwrap();
        for (id, used) in [("a", 1), ("b", 3), ("c", 2)] {
            let origin = Origin {
                from: "x".into(),
                how: "fork".into(),
                at: String::new(),
            };
            save_session(
                t.path(),
                &SessionInfo {
                    id: id.into(),
                    used,
                    origin,
                    ..SessionInfo::default()
                },
            )
            .unwrap();
        }
        fs::create_dir(t.path().join("sessions/empty")).unwrap();
        let all = list_sessions(t.path());
        assert_eq!(
            all.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["b", "c", "a"]
        );
        assert_eq!(all[0].origin.how, "fork");
        assert_eq!(load_session(t.path(), "../sessions/a"), None);
    }

    #[test]
    fn a_session_of_an_earlier_version_is_read() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir_all(t.path().join("sessions/s")).unwrap();
        let old = r#"{"cwd":"/w","title":"T","model":"m","effort":"","used":5,"named":true,"from":"","how":"","at":""}"#;
        fs::write(t.path().join("sessions/s/session.json"), old).unwrap();
        let s = load_session(t.path(), "s").unwrap();
        assert_eq!(
            (s.title.as_str(), s.named, s.mode, s.permissions),
            ("T", true, AgentMode::Chat, None)
        );
    }
}
