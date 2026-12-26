//! cheaphand's own record of its sessions, one folder each under `sessions/`. The runtime keeps the
//! conversations; this says which are cheaphand's, and where each ran.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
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
    /// The rewind that it came from was taken back, and nothing was said in it since.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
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

    /// The one that a rewind left for this one.
    fn rewound(&self) -> Option<&str> {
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
            undone: false,
            call: String::new(),
            done: false,
        }
    }
}

/// What a session's agent is still to hear with the next message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Owed {
    /// Messages of the user's that show as said, as the model was to get them.
    pub said: Vec<String>,
    /// Those that still waited.
    pub waits: Vec<String>,
    /// What the harness has to say.
    pub notices: Vec<String>,
    /// The last message that the model had read by then. While the session is closed it may read
    /// more of these.
    pub after: String,
    /// What waited goes by itself since the session was opened again, and that isn't through.
    pub went: bool,
}

impl Owed {
    pub fn is_none(&self) -> bool {
        self.said.is_empty() && self.waits.is_empty() && self.notices.is_empty()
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
    /// What was said and noted that its agent didn't hear before it was closed.
    #[serde(skip_serializing_if = "Owed::is_none")]
    pub owed: Owed,
    /// Its last turn was at work or failed, where that is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unfinished: Option<bool>,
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

/// What a file is known by: another one under its name, or a change to it, has another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mark {
    file: (u64, u64),
    size: u64,
    changed: (i64, i64),
}

impl Mark {
    /// `None` without a file, and for one that changed a moment ago: it could change again without
    /// getting another time.
    pub fn of(path: &Path) -> Option<Self> {
        const MOMENT: i64 = 2;
        let m = fs::metadata(path).ok()?;
        let now = (now_ms() / 1000) as i64;
        (m.ctime() + MOMENT < now).then(|| Self {
            file: (m.dev(), m.ino()),
            size: m.len(),
            changed: (m.ctime(), m.ctime_nsec()),
        })
    }
}

/// What was read of the files of many sessions, so that a list of them reads only those anew that
/// changed.
pub(crate) struct Known<K, T>(LazyLock<Mutex<HashMap<PathBuf, (K, T)>>>);

impl<K: PartialEq, T: Clone> Known<K, T> {
    pub const fn new() -> Self {
        Self(LazyLock::new(Mutex::default))
    }

    /// What is known of `path` as long as it has the same mark, or else what `read` gives. A read
    /// that fails may do better the next time, so it isn't remembered.
    pub fn get<E>(
        &self,
        path: &Path,
        mark: Option<K>,
        read: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let all = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(mark) = mark else {
            return read();
        };
        if let Some((_, t)) = all().get(path).filter(|(m, _)| *m == mark) {
            return Ok(t.clone());
        }
        let t = read()?;
        all().insert(path.to_owned(), (mark, t.clone()));
        Ok(t)
    }

    /// Lets go of those that aren't `there` any more. There are `count` that are.
    pub fn keep(&self, count: usize, there: impl Fn(&Path) -> bool) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if all.len() > count {
            all.retain(|p, _| there(p));
        }
    }
}

static SESSIONS: Known<Mark, Option<SessionInfo>> = Known::new();
static ABOUTS: Known<Mark, About> = Known::new();

/// Where a record that couldn't be read is put.
const OLD: &str = "session.json.damaged";
const OLD_ABOUT: &str = "about.json.damaged";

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
    write_session_as(home, &id, title, cwd, hears).map(|()| id)
}

/// The same with an id that was given to it before.
pub fn write_session_as(
    home: &Path,
    id: &str,
    title: &str,
    cwd: &Path,
    hears: &str,
) -> io::Result<()> {
    let now = now_ms();
    let s = SessionInfo {
        id: id.to_owned(),
        title: title.to_owned(),
        named: !title.is_empty(),
        cwd: cwd.to_owned(),
        hears: hears.to_owned(),
        used: now,
        created: now,
        ..SessionInfo::default()
    };
    save_session(home, &s)
}

/// Where the comments on what a session did are.
pub fn notes_path(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("notes.json")
}

/// Changes the record of a session that isn't open: an open one writes its own. One that can't be
/// read now stays as it is.
pub fn edit_session(
    home: &Path,
    id: &str,
    change: impl FnOnce(&mut SessionInfo),
) -> io::Result<()> {
    let Some(mut s) = read_session(home, id)? else {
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

/// Whether an id is a name in the folder of the sessions, and never a way out of it.
fn is_name(id: &str) -> bool {
    !id.is_empty() && !id.contains(['/', '\0']) && !id.starts_with('.')
}

fn record_of(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("session.json")
}

pub fn load_session(home: &Path, id: &str) -> Option<SessionInfo> {
    read_session(home, id).unwrap_or_else(|_| Some(unread(home, id)))
}

/// What is known of a session whose record can't be read now.
fn unread(home: &Path, id: &str) -> SessionInfo {
    SessionInfo {
        id: id.to_owned(),
        ..salvaged("", record_of(home, id))
    }
}

/// The record of a session, if there is one. The error is one of reading it, which may pass.
fn read_session(home: &Path, id: &str) -> io::Result<Option<SessionInfo>> {
    if !is_name(id) {
        return Ok(None);
    }
    let path = record_of(home, id);
    // Without one it isn't saved yet, or is no session.
    let Some(bytes) = read_if_there(&path)? else {
        return Ok(None);
    };
    let read = String::from_utf8_lossy(&bytes);
    let s = serde_json::from_str(&read).unwrap_or_else(|_| salvaged(&read, path));
    Ok(Some(SessionInfo {
        id: id.to_owned(),
        ..s
    }))
}

fn read_if_there(path: &Path) -> io::Result<Option<Vec<u8>>> {
    use io::ErrorKind::{NotADirectory, NotFound};
    match fs::read(path) {
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => Ok(None),
        read => read.map(Some),
    }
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
            undone: value("undone") == Some(true.into()),
            call: word("call"),
            done: false,
        },
        damaged: Some(path),
        ..SessionInfo::default()
    }
}

pub(crate) const ABOUT: &str = "about.json";

/// What its owner keeps about a session, in a file of its own: the session writes the other one.
/// Whoever changes it takes [`read_about`].
pub fn load_about(home: &Path, id: &str) -> About {
    read_about(home, id).unwrap_or_default()
}

/// The same for a change to it, which would lose all that can't be read now.
///
/// # Errors
/// If there is something and it can't be read. A damaged file isn't that: it is put aside when it is
/// written anew.
pub fn read_about(home: &Path, id: &str) -> io::Result<About> {
    if !is_name(id) {
        return Ok(About::default());
    }
    let path = session_dir(home, id).join(ABOUT);
    ABOUTS.get(&path, Mark::of(&path), || {
        let bytes = read_if_there(&path)?.unwrap_or_default();
        Ok(serde_json::from_slice(&bytes).unwrap_or_default())
    })
}

/// The same, or `None` where there is something that can't be read or is damaged.
pub(crate) fn about_of(home: &Path, id: &str) -> Option<About> {
    if !is_name(id) {
        return Some(About::default());
    }
    match read_if_there(&session_dir(home, id).join(ABOUT)).ok()? {
        Some(b) => serde_json::from_slice(&b).ok(),
        None => Some(About::default()),
    }
}

pub fn save_about(home: &Path, id: &str, about: &About) -> io::Result<()> {
    let dir = session_dir(home, id);
    fs::create_dir_all(&dir)?;
    let at = dir.join(ABOUT);
    let damaged = |b: Vec<u8>| serde_json::from_slice::<About>(&b).is_err();
    if read_if_there(&at)?.is_some_and(damaged) {
        fs::rename(&at, dir.join(OLD_ABOUT))?;
    }
    write_whole(&at, &serde_json::to_string(about)?)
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

/// The sessions that were left at a rewind, each with the one that goes on in its place: the last
/// one, where there are several. Once a rewind is taken back, that is the one that it had left.
/// `all` has the latest first.
pub fn left_for<'a>(all: impl IntoIterator<Item = &'a SessionInfo>) -> HashMap<&'a str, &'a str> {
    let mut next = HashMap::new();
    for s in all {
        let Some(from) = s.origin.rewound() else {
            continue;
        };
        if s.origin.undone {
            next.insert(s.id.as_str(), from);
        } else {
            next.entry(from).or_insert(s.id.as_str());
        }
    }
    next
}

/// Which session goes on in the place of this one, if it was left.
pub fn goes_on_in<'a>(next: &HashMap<&'a str, &'a str>, id: &str) -> Option<&'a str> {
    let mut now = *next.get(id)?;
    // No more often than there are any, should they go round.
    for _ in 0..next.len() {
        let Some(n) = next.get(now) else { break };
        now = n;
    }
    Some(now)
}

fn all_sessions(home: &Path) -> Vec<SessionInfo> {
    let dirs = fs::read_dir(home.join("sessions")).into_iter().flatten();
    let ids = dirs.flatten().map(|e| e.file_name());
    let ids: HashSet<String> = ids.map(|n| n.to_string_lossy().into_owned()).collect();
    let read = |id: &String| {
        let path = record_of(home, id);
        let read = SESSIONS.get(&path, Mark::of(&path), || read_session(home, id));
        read.unwrap_or_else(|_| Some(unread(home, id)))
    };
    let mut out: Vec<_> = ids.iter().filter_map(read).collect();
    let there = |p: &Path| {
        let id = p.parent().and_then(Path::file_name);
        id.is_some_and(|id| ids.contains(&*id.to_string_lossy()))
    };
    SESSIONS.keep(ids.len(), there);
    ABOUTS.keep(ids.len(), there);
    out.sort_by(|a, b| (b.used, &a.id).cmp(&(a.used, &b.id)));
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
/// Most of all that output together, but for that of the last day.
const MOST_OUTPUT: u64 = 1_073_741_824;
const DAY: Duration = Duration::from_secs(86_400);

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

/// Whether nobody has the output of a command open to write to it.
fn is_let_go(path: &Path) -> bool {
    File::open(path).is_ok_and(|f| f.try_lock().is_ok())
}

/// Removes the output that commands left behind weeks ago, and the oldest where it is too much. That
/// of a command that still runs stays, however long it was quiet.
pub fn sweep_output(home: &Path) {
    let dirs = fs::read_dir(home.join("sessions"))
        .into_iter()
        .flatten()
        .flatten();
    let files = dirs.filter_map(|d| fs::read_dir(d.path()).ok()).flatten();
    let mut all: Vec<_> = files
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().starts_with("output-"))
        .filter_map(|f| {
            let m = f.metadata().ok()?;
            let age = m.modified().ok()?.elapsed().unwrap_or_default();
            Some((age, m.len(), f.path()))
        })
        .filter(|(age, ..)| *age > DAY)
        .collect();
    all.sort_unstable();
    let mut sum = 0;
    for (age, size, path) in all {
        sum += size;
        if (age > OUTPUT_STAYS || sum > MOST_OUTPUT) && is_let_go(&path) {
            let _ = fs::remove_file(path);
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
    fn only_a_file_that_changed_is_read_anew() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path().join("f");
        fs::write(&at, "1").unwrap();
        // Another change now could go unseen, so it isn't remembered yet.
        assert_eq!(
            (Mark::of(&at), Mark::of(&t.path().join("none"))),
            (None, None)
        );
        let mark = |size| {
            Some(Mark {
                file: (1, 1),
                size,
                changed: (1, 1),
            })
        };
        let known = Known::new();
        let failed = known.get(&at, mark(1), || Err::<u8, _>("no more files can be open"));
        assert!(failed.is_err());
        let read = |mark, now| known.get(&at, mark, || Ok::<_, ()>(now)).unwrap();
        assert_eq!((read(None, 1), read(mark(1), 2)), (1, 2));
        assert_eq!((read(mark(1), 3), read(mark(2), 4)), (2, 4));
        assert_eq!((read(mark(2), 5), read(None, 6)), (4, 6));
        known.keep(0, |_| false);
        assert_eq!(read(mark(2), 7), 7);
    }

    #[test]
    fn old_output_goes_and_too_much_of_it_too() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("sessions/s");
        fs::create_dir_all(&dir).unwrap();
        // None of it is on the disk.
        let put = |name: &str, days: u32, size: u64| {
            let f = File::create(dir.join(name)).unwrap();
            f.set_len(size).unwrap();
            f.set_modified(SystemTime::now() - DAY * days).unwrap();
        };
        put("output-1-1.txt", 0, MOST_OUTPUT);
        put("output-1-2.txt", 0, MOST_OUTPUT);
        put("output-2-1.txt", 3, 5);
        put("said.md", 90, MOST_OUTPUT);
        sweep_output(t.path());
        let left = || {
            let all = fs::read_dir(&dir).unwrap();
            let mut all: Vec<_> = all.map(|f| f.unwrap().file_name()).collect();
            all.sort();
            all
        };
        // What the last day brought doesn't count.
        let all = ["output-1-1.txt", "output-1-2.txt", "output-2-1.txt"];
        assert_eq!(left(), [&all[..], &["said.md"]].concat());
        fs::remove_file(dir.join("output-2-1.txt")).unwrap();
        fs::remove_file(dir.join("output-1-1.txt")).unwrap();
        put("output-1-2.txt", 2, MOST_OUTPUT / 2);
        put("output-3-1.txt", 4, MOST_OUTPUT / 4);
        put("output-4-1.txt", 5, MOST_OUTPUT / 2);
        put("output-5-1.txt", 15, 5);
        sweep_output(t.path());
        assert_eq!(left(), ["output-1-2.txt", "output-3-1.txt", "said.md"]);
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
    fn a_rewind_is_followed_until_it_is_taken_back() {
        let rewind = |id: &str, from: &str, undone| SessionInfo {
            id: id.into(),
            origin: Origin {
                from: from.into(),
                how: "rewind".into(),
                undone,
                ..Origin::default()
            },
            ..SessionInfo::default()
        };
        let now = |all: &[SessionInfo], id: &str| goes_on_in(&left_for(all), id).map(str::to_owned);
        let mut all = vec![rewind("c", "b", false), rewind("b", "a", false)];
        assert_eq!((now(&all, "a"), now(&all, "c")), (Some("c".into()), None));
        all[0].origin.undone = true;
        assert_eq!(now(&all, "a"), Some("b".into()));
        assert_eq!((now(&all, "b"), now(&all, "c")), (None, Some("b".into())));
        all[1].origin.undone = true;
        assert_eq!((now(&all, "a"), now(&all, "c")), (None, Some("a".into())));
        // Another rewind of the same one.
        all.insert(0, rewind("d", "a", false));
        assert_eq!(now(&all, "c"), Some("d".into()));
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
    fn what_cannot_be_read_now_is_not_written_over() {
        let t = tempfile::tempdir().unwrap();
        // A folder under its name is there and can't be read, for root too.
        let at = |name: &str| t.path().join("sessions/s").join(name);
        fs::create_dir_all(at("session.json")).unwrap();
        fs::create_dir_all(at(ABOUT)).unwrap();
        assert!(edit_session(t.path(), "s", |s| s.title = "T".into()).is_err());
        assert!(at("session.json").is_dir() && !at(OLD).exists());
        assert!(load_session(t.path(), "s").unwrap().damaged.is_some());
        assert!(read_about(t.path(), "s").is_err());
        assert!(save_about(t.path(), "s", &About::default()).is_err());
        assert!(read_about(t.path(), "none").is_ok());
        fs::remove_dir(at(ABOUT)).unwrap();
        fs::write(at(ABOUT), "{\"tags\":[").unwrap();
        save_about(t.path(), "s", &read_about(t.path(), "s").unwrap()).unwrap();
        assert_eq!(fs::read_to_string(at(OLD_ABOUT)).unwrap(), "{\"tags\":[");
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
