//! cheaphand's own record of its sessions, one folder each under `sessions/`. The runtime keeps the
//! conversations; this says which are cheaphand's, and where each ran.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cheaphand_protocol::{About, AgentMode, Permissions, Rule};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::write_whole;

/// How a session came about that an agent handed something off to.
pub const HANDED: &str = "handed";

/// How a session came from another one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Origin {
    /// The session it came from, or empty.
    pub from: String,
    /// `fork`, `rewind`, `agent` for one that the agent of that session started because its user
    /// asked for it, `handed` for one that it handed something off to, `copilot` for a copy of one of
    /// Copilot CLI, or the kind of a chat beside it, such as `side` or `intent`.
    pub how: String,
    /// The message it stops before, or empty for all of them.
    pub at: String,
    /// For a chat beside a session, the one that it goes on from since a rewind.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub again: String,
    /// The call that handed it off, and whether that has its result.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub call: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
}

impl Origin {
    /// Whether it is a chat beside a session, which is in no list of them.
    pub fn is_beside(&self) -> bool {
        !matches!(
            self.how.as_str(),
            "" | "fork" | "rewind" | "agent" | HANDED | crate::elsewhere::FROM_CLI
        )
    }

    /// The one that this goes on from since a rewind.
    pub fn rewound(&self) -> Option<&str> {
        let from = if self.how == "rewind" {
            &self.from
        } else {
            &self.again
        };
        Some(from.as_str()).filter(|f| !f.is_empty())
    }

    /// How a copy of `id`, which came about in this way, came about.
    pub(crate) fn copied(&self, id: &str, rewind: bool, at: String) -> Self {
        let beside = self.is_beside();
        let id = id.to_owned();
        Self {
            // The copy of a chat beside a session is one as well.
            from: if beside {
                self.from.clone()
            } else {
                id.clone()
            },
            how: match (beside, rewind) {
                (true, _) => self.how.clone(),
                (_, true) => "rewind".to_owned(),
                _ => "fork".to_owned(),
            },
            at,
            again: if beside && rewind { id } else { String::new() },
            call: String::new(),
            done: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionInfo {
    #[serde(skip)]
    pub id: String,
    pub cwd: PathBuf,
    /// The folder with what it is about, where it doesn't work in that itself.
    #[serde(skip_serializing_if = "none")]
    pub about: PathBuf,
    pub title: String,
    pub model: String,
    pub effort: String,
    pub mode: AgentMode,
    pub permissions: Option<Permissions>,
    /// The rules that hold for it alone.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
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
    /// What its agent is to hear with the next message, since it came from another machine.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub came: String,
    #[serde(flatten)]
    pub origin: Origin,
    /// Its record, if that can't be read, and then little of the rest is known.
    #[serde(skip)]
    pub damaged: Option<PathBuf>,
}

fn none(at: &Path) -> bool {
    at.as_os_str().is_empty()
}

impl SessionInfo {
    /// What it is called in a list.
    pub fn called(&self) -> String {
        let short: String = self.id.chars().take(8).collect();
        match (&self.damaged, self.title.as_str()) {
            (None, title) => title.to_owned(),
            (Some(_), "") => format!("Damaged session {short}"),
            (Some(_), title) => format!("{title} (damaged)"),
        }
    }

    /// What there is to say of a record that can't be read.
    pub fn damage(&self) -> Option<String> {
        let path = self.damaged.as_ref()?;
        let lost = if self.cwd.as_os_str().is_empty() {
            "its title, folder and model"
        } else {
            "some of what it says"
        };
        Some(format!(
            "The record of this session can't be read, so {lost} may be lost: {}. The conversation is kept elsewhere. The next message writes the record anew and keeps the old one as {OLD}.",
            path.display()
        ))
    }
}

/// Where a record that couldn't be read is put.
const OLD: &str = "session.json.damaged";

/// Now, in milliseconds of Unix time.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// The time of day here, and the day too where that isn't today.
pub fn clock(ms: u64) -> String {
    let zone = jiff::tz::TimeZone::system();
    let Ok(t) = jiff::Timestamp::from_millisecond(ms as i64) else {
        return String::new();
    };
    let t = t.to_zoned(zone.clone());
    let today = jiff::Timestamp::now().to_zoned(zone);
    let how = match (t.date() == today.date(), t.year() == today.year()) {
        (true, _) => "%H:%M",
        (_, true) => "%b %-d %H:%M",
        _ => "%Y-%m-%d %H:%M",
    };
    t.strftime(how).to_string()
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
    let at = dir.join("session.json");
    if at.exists() && load_session(home, &s.id).is_some_and(|s| s.damaged.is_some()) {
        fs::rename(&at, dir.join(OLD))?;
    }
    write_whole(&at, &serde_json::to_string(s)?)
}

/// Writes down a new session that nobody has opened yet, and gives its id. Its agent hears `hears`
/// with the first message.
pub fn write_session(home: &Path, title: &str, cwd: &Path, hears: &str) -> io::Result<String> {
    let id = Uuid::new_v4().to_string();
    let now = now_ms();
    let s = SessionInfo {
        id: id.clone(),
        title: title.to_owned(),
        named: !title.is_empty(),
        cwd: cwd.to_owned(),
        hears: hears.to_owned(),
        used: now,
        created: now,
        ..SessionInfo::default()
    };
    save_session(home, &s).map(|()| id)
}

/// Where the comments on what a session did are.
pub fn notes_path(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("notes.json")
}

/// Changes the record of a session that isn't open: an open one writes its own.
pub fn edit_session(
    home: &Path,
    id: &str,
    change: impl FnOnce(&mut SessionInfo),
) -> io::Result<()> {
    let Some(mut s) = load_session(home, id) else {
        return Ok(());
    };
    change(&mut s);
    save_session(home, &s)
}

/// Takes away the record of a session that nobody has opened yet.
pub fn drop_session(home: &Path, id: &str) -> io::Result<()> {
    match load_session(home, id) {
        Some(s) if !s.hears.is_empty() => forget_session(home, id),
        _ => Ok(()),
    }
}

pub fn load_session(home: &Path, id: &str) -> Option<SessionInfo> {
    // An id is a name in that folder and never a way out of it.
    if id.is_empty() || id.contains(['/', '\0']) || id.starts_with('.') {
        return None;
    }
    let path = session_dir(home, id).join("session.json");
    let read = match fs::read(&path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        // It isn't saved yet, or is no session.
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return None;
        }
        Err(_) => String::new(),
    };
    let s = serde_json::from_str(&read).unwrap_or_else(|_| salvaged(&read, path));
    Some(SessionInfo {
        id: id.to_owned(),
        ..s
    })
}

/// What can still be read of a damaged record.
fn salvaged(text: &str, path: PathBuf) -> SessionInfo {
    let value = |key: &str| {
        let (_, rest) = text.split_once(&format!("\"{key}\":"))?;
        serde_json::Deserializer::from_str(rest)
            .into_iter::<serde_json::Value>()
            .next()?
            .ok()
    };
    let word = |key: &str| {
        let v = value(key);
        v.as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let changed = fs::metadata(&path)
        .or_else(|_| fs::metadata(path.parent().unwrap_or(&path)))
        .and_then(|m| m.modified())
        .ok();
    let changed = changed.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    // Only a chat beside a session has this file.
    let beside = path.with_file_name("said.md").exists();
    let how = match word("how") {
        how if how.is_empty() && beside => "side".to_owned(),
        how => how,
    };
    SessionInfo {
        cwd: word("cwd").into(),
        title: word("title"),
        model: word("model"),
        effort: word("effort"),
        profile: word("profile"),
        used: value("used")
            .and_then(|v| v.as_u64())
            .or(changed.map(|t| t.as_millis() as u64))
            .unwrap_or_default(),
        origin: Origin {
            from: word("from"),
            how,
            at: word("at"),
            again: word("again"),
            call: word("call"),
            done: false,
        },
        damaged: Some(path),
        ..SessionInfo::default()
    }
}

pub(crate) const ABOUT: &str = "about.json";

/// What its owner keeps about a session, in a file of its own: the session writes the other one.
pub fn load_about(home: &Path, id: &str) -> About {
    if id.is_empty() || id.contains(['/', '\0']) || id.starts_with('.') {
        return About::default();
    }
    let text = fs::read_to_string(session_dir(home, id).join(ABOUT));
    let read = text.ok().and_then(|t| serde_json::from_str(&t).ok());
    read.unwrap_or_default()
}

pub fn save_about(home: &Path, id: &str, about: &About) -> io::Result<()> {
    let dir = session_dir(home, id);
    fs::create_dir_all(&dir)?;
    write_whole(&dir.join(ABOUT), &serde_json::to_string(about)?)
}

/// Every session, the latest first, without the chats beside them.
pub fn list_sessions(home: &Path) -> Vec<SessionInfo> {
    let mut all = all_sessions(home);
    all.retain(|s| !s.origin.is_beside());
    all
}

/// The chats beside sessions, the latest first, also those that were left with a rewind.
pub fn sessions_beside(home: &Path) -> Vec<SessionInfo> {
    let mut all = all_sessions(home);
    all.retain(|s| s.origin.is_beside());
    all
}

/// Has a chat stand beside another session than it did.
pub fn put_beside(home: &Path, id: &str, main: &str) -> io::Result<()> {
    edit_session(home, id, |s| {
        if s.origin.is_beside() {
            main.clone_into(&mut s.origin.from);
        }
    })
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

/// Whether the disk that `dir` is on has no room for a page of text.
pub(crate) fn is_full(dir: &Path) -> bool {
    room_in(dir).is_err_and(|e| no_room(&e))
}

/// Whether a page of text can be written in `dir`.
pub(crate) fn room_in(dir: &Path) -> io::Result<()> {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let n = LAST.fetch_add(1, Ordering::Relaxed);
    let at = dir.join(format!(".room-{}-{n}", std::process::id()));
    let wrote = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&at)
        .and_then(|mut f| f.write_all(&[b' '; 32_768]));
    let _ = fs::remove_file(&at);
    wrote
}

/// Why something couldn't be read or written, in plain words.
pub(crate) fn in_words(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "you have no permission".to_owned(),
        io::ErrorKind::ReadOnlyFilesystem => "the disk can only be read".to_owned(),
        io::ErrorKind::InvalidData => "it isn't text in UTF-8".to_owned(),
        _ => e.to_string(),
    }
}

/// Why nothing can be done in a folder, if so: it is gone, or closed to the user.
pub(crate) fn no_way_in(dir: &Path) -> Option<&'static str> {
    // Whoever may go in can ask for what is in there, too.
    match fs::metadata(dir.join(".")) {
        Ok(_) => None,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            Some("can't be entered (you have no permission)")
        }
        Err(_) => Some("is gone"),
    }
}

pub(crate) fn no_room(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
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

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_known_by_its_error_and_a_closed_folder_too() {
        let mut full = File::options().write(true).open("/dev/full").unwrap();
        assert!(no_room(&full.write_all(b"x").unwrap_err()));
        let t = tempfile::tempdir().unwrap();
        assert!(!is_full(t.path()) && room_in(t.path()).is_ok());
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 0);
        assert_eq!(no_way_in(t.path()), None);
        let gone = t.path().join("gone");
        assert!(!is_full(&gone) && room_in(&gone).is_err());
        assert_eq!(no_way_in(&gone), Some("is gone"));
    }

    #[test]
    fn sessions_are_listed_with_the_latest_first() {
        let t = tempfile::tempdir().unwrap();
        for (id, used) in [("a", 1), ("b", 3), ("c", 2)] {
            let origin = Origin {
                from: "x".into(),
                how: "fork".into(),
                ..Origin::default()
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
    fn a_damaged_record_is_not_a_lost_session() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path().join("sessions/s/session.json");
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(&at, r#"{"cwd":"/w","title":"Fix \"it\"","model":"m","us"#).unwrap();
        let s = load_session(t.path(), "s").unwrap();
        assert_eq!((s.cwd.as_path(), s.model.as_str()), (Path::new("/w"), "m"));
        assert_eq!(s.called(), "Fix \"it\" (damaged)");
        for rubbish in [&b"\xff\0"[..], b"", b"[1]"] {
            fs::write(&at, rubbish).unwrap();
            let all = list_sessions(t.path());
            assert_eq!(all[0].called(), "Damaged session s");
            assert!(
                all[0].used > 0 && all[0].damage().unwrap().contains("sessions/s/session.json")
            );
        }
        save_session(t.path(), &load_session(t.path(), "s").unwrap()).unwrap();
        assert_eq!(load_session(t.path(), "s").unwrap().damaged, None);
        assert!(at.with_file_name(OLD).exists());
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
