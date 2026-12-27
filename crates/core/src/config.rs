//! Settings: `config.json` in cheaphand's own folder (`$CHEAPHAND_HOME`, or `~/.cheaphand`).

use std::collections::{BTreeMap, btree_map};
use std::fs::{self, File, Metadata};
use std::io::{self, ErrorKind, Write};
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cheaphand_protocol::{AgentMode, Permissions};
use serde_json::{Map, Value, json};
use thiserror::Error;

use crate::alike::Alike;
use crate::json::Json;
use crate::limits::CompactRules;
use crate::mcp::ServersOff;
use crate::profile::read_rules;
use crate::settings::{self, Setting};
use crate::theirs::{Lent, Theirs, Tool};

/// The environment that a session's settings and sign-in come from: that of whoever started it.
/// Sessions of one terminal, and all that a session keeps it for, share one until they change it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Env(Arc<BTreeMap<String, String>>);

impl Env {
    /// The same, in the memory of another session that has it alike.
    pub(crate) fn shared(self) -> Self {
        static ALL: Alike<BTreeMap<String, String>> = Alike::new();
        Self(ALL.one(self.0))
    }
}

impl Deref for Env {
    type Target = BTreeMap<String, String>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Env {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.0)
    }
}

impl FromIterator<(String, String)> for Env {
    fn from_iter<T: IntoIterator<Item = (String, String)>>(all: T) -> Self {
        Self(Arc::new(all.into_iter().collect()))
    }
}

impl From<BTreeMap<String, String>> for Env {
    fn from(all: BTreeMap<String, String>) -> Self {
        Self(Arc::new(all))
    }
}

impl From<Env> for BTreeMap<String, String> {
    fn from(env: Env) -> Self {
        Arc::unwrap_or_clone(env.0)
    }
}

impl<const N: usize> From<[(String, String); N]> for Env {
    fn from(all: [(String, String); N]) -> Self {
        all.into_iter().collect()
    }
}

impl<'a> IntoIterator for &'a Env {
    type Item = (&'a String, &'a String);
    type IntoIter = btree_map::Iter<'a, String, String>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl IntoIterator for Env {
    type Item = (String, String);
    type IntoIter = btree_map::IntoIter<String, String>;

    fn into_iter(self) -> Self::IntoIter {
        Arc::unwrap_or_clone(self.0).into_iter()
    }
}

/// The variables of this process, but those that aren't UTF-8.
pub fn own_env() -> Env {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// When a file was changed last, and which it was.
pub type Stamp = (u64, u64, i64, i64);

pub(crate) fn stamp_of(file: &Path) -> Option<Stamp> {
    let m = fs::metadata(file).ok()?;
    Some((m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
}

/// The settings could not be read; `why` says what to fix.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("{}: {why}", path.display())]
    Bad { path: PathBuf, why: String },
    #[error("{} can't be written: {source}", path.display())]
    Write { path: PathBuf, source: io::Error },
}

#[derive(Debug, Clone)]
pub struct Config {
    /// cheaphand's folder, and the user's.
    pub home: PathBuf,
    pub user_home: PathBuf,
    /// The model to use; empty takes the account's default.
    pub model: String,
    pub effort: String,
    pub mode: AgentMode,
    pub permissions: Permissions,
    pub allow: Vec<String>,
    pub ask: Vec<String>,
    pub deny: Vec<String>,
    /// How often autopilot goes on by itself without the user, 0 for no limit.
    pub autopilot_turns: u64,
    pub goal_turns: u64,
    /// How many AI credits autopilot or a goal may use, 0 for no limit.
    pub most_credits: u64,
    /// Have the provider keep what it cached of a conversation while the session's tools work.
    pub keep_warm: bool,
    /// The model for plan mode; empty takes the session's.
    pub plan_model: String,
    /// The model that judges commands; empty takes the session's.
    pub judge_model: String,
    /// Let the model put questions with choices to the user.
    pub questions: bool,
    /// Keep commands from writing outside the project.
    pub sandbox: bool,
    /// Whether sessions go to other machines, and come from them.
    pub move_sessions: bool,
    pub sandbox_network: bool,
    /// Seconds a command may run when the model names no limit.
    pub bash_timeout: u64,
    /// Most bytes of a command's output the model is given.
    pub output_limit: usize,
    /// Summarize a conversation that gets long, and when.
    pub compact: bool,
    pub compact_rules: CompactRules,
    /// What every summary has to keep.
    pub compact_keep: String,
    /// Offer the model the `agent` tool, with which it hands tasks to sub-agents.
    pub agents: bool,
    /// How many levels of sub-agents there may be. 1 keeps them from starting their own.
    pub agent_depth: u64,
    /// Built-in Copilot tools to offer besides `bash`, by name.
    pub tools: Vec<String>,
    pub skill_dirs: Vec<PathBuf>,
    /// Plugins, or folders of them, besides those in `plugins/` of cheaphand's own folder.
    pub plugins: Vec<PathBuf>,
    /// The names of plugins and skills that are switched off.
    pub plugins_off: Vec<String>,
    pub skills_off: Vec<String>,
    /// Folders whose instructions, skills and MCP servers may be loaded.
    pub trusted: Vec<PathBuf>,
    /// MCP servers by name.
    pub mcp: Value,
    /// When they run, where one doesn't say so itself: a name of [`crate::mcp::Runs`].
    pub mcp_runs: String,
    /// All of their tools are told with every request, and not looked up.
    pub mcp_listed: bool,
    /// And which of them the user turned off.
    pub servers_off: ServersOff,
    /// A model provider with its own key, in place of GitHub Copilot.
    pub provider: Value,
    /// The path of the `copilot-runtime` program; empty looks for it.
    pub runtime: PathBuf,
    /// A file whose text replaces the built-in system prompt.
    pub prompt_file: PathBuf,
    /// The profile of new sessions, or `auto`, and those of some models by name.
    pub profile: String,
    pub profile_rules: Vec<(String, String)>,
    /// The programs whose setup is used here too, the first being the first to be asked.
    pub uses: Vec<Tool>,
    /// Where those keep it.
    pub(crate) theirs: Theirs,
    /// Remember the project's files before each message.
    pub snapshots: bool,
    /// The file as it was read.
    pub raw: Value,
    /// What the user should know about the file, such as a setting that isn't one.
    pub notes: Vec<String>,
}

/// What a project's own file may set, once its folder is trusted. Nothing that would run a
/// program, send data elsewhere or ask less than the user wants.
const OF_PROJECTS: [&str; 14] = [
    "model",
    "profile",
    "profile_rules",
    "plan_model",
    "effort",
    "allow",
    "ask",
    "deny",
    "compact_at",
    "compact_rules",
    "compact_keep",
    "bash_timeout",
    "agents",
    "mcp_listed",
];

/// Most levels of sub-agents.
pub(crate) const DEEPEST: u64 = 5;

pub fn home_dir(env: &Env) -> PathBuf {
    match env.get("CHEAPHAND_HOME").filter(|h| !h.is_empty()) {
        Some(h) => PathBuf::from(h),
        None => Path::new(env.get("HOME").map_or("/", String::as_str)).join(".cheaphand"),
    }
}

/// What a session has from the settings of another program, and what it would have without them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Borrowed {
    pub model: Option<String>,
    pub mode: Option<AgentMode>,
    /// The program that the mode is from.
    pub mode_of: Option<Tool>,
    pub own_mode: AgentMode,
    pub own_plan_model: String,
}

impl Borrowed {
    /// Which of these are as they are for that.
    pub fn told(&self, model: &str, mode: AgentMode) -> Vec<String> {
        let model = self.model.as_deref() == Some(model);
        let all = [("model", model), ("mode", self.mode == Some(mode))];
        { all.iter().filter(|a| a.1) }
            .map(|a| a.0.to_owned())
            .collect()
    }
}

impl Config {
    pub fn path(&self) -> PathBuf {
        self.home.join("config.json")
    }

    pub fn load(env: &Env) -> Result<Self, ConfigError> {
        let home = home_dir(env);
        let path = home.join("config.json");
        let raw = read_object(&path)?.unwrap_or_default();
        let user_home = env.get("HOME").map(PathBuf::from).unwrap_or_default();
        let mut c = Self::from_values(home, user_home, raw, &path)?;
        c.theirs = Theirs::of(env, &c.user_home);
        Ok(c)
    }

    /// What tells the file from one that was changed.
    pub fn stamp(&self) -> Option<Stamp> {
        stamp_of(&self.path())
    }

    /// The settings as they are in the file by now.
    ///
    /// # Errors
    /// If it can't be read as settings.
    pub(crate) fn read_again(&self) -> Result<Self, ConfigError> {
        let path = self.path();
        let raw = read_object(&path)?.unwrap_or_default();
        let mut c = Self::from_values(self.home.clone(), self.user_home.clone(), raw, &path)?;
        c.theirs = self.theirs.clone();
        Ok(c)
    }

    /// The settings as they hold in a project: its own `.cheaphand/config.json` adds to the user's.
    /// A file that can't be used is left out with a note, because the user may not be its author.
    pub fn in_project(&self, root: &Path) -> Self {
        let path = root.join(".cheaphand/config.json");
        let theirs = match read_object(&path) {
            Ok(Some(v)) => v,
            Ok(None) => return self.clone(),
            Err(e) => return self.noting(format!("{e}, so this project's settings are left out.")),
        };
        let mut all = self.raw.as_object().cloned().unwrap_or_default();
        let mut notes = Vec::new();
        for (key, v) in theirs {
            if !OF_PROJECTS.contains(&key.as_str()) {
                notes.push(format!(
                    "{} sets {key:?}, which only your own settings may.",
                    path.display()
                ));
            } else if matches!(
                key.as_str(),
                "allow" | "ask" | "deny" | "compact_rules" | "profile_rules"
            ) {
                let mut list = v.as_array().cloned().unwrap_or_default();
                list.extend(self.raw.list(&key).iter().cloned());
                all.insert(key, Value::Array(list));
            } else {
                all.entry(key).or_insert(v);
            }
        }
        match Self::from_values(self.home.clone(), self.user_home.clone(), all, &path) {
            Ok(mut c) => {
                c.raw = self.raw.clone();
                c.theirs = self.theirs.clone();
                c.notes = self.notes.iter().cloned().chain(notes).collect();
                c
            }
            Err(e) => self.noting(format!("{e}, so this project's settings are left out.")),
        }
    }

    fn noting(&self, note: String) -> Self {
        let mut c = self.clone();
        c.notes.push(note);
        c
    }

    fn from_values(
        home: PathBuf,
        user_home: PathBuf,
        raw: Map<String, Value>,
        path: &Path,
    ) -> Result<Self, ConfigError> {
        let bad = |why: String| ConfigError::Bad {
            path: path.to_owned(),
            why,
        };
        let mut notes = Vec::new();
        for (key, v) in &raw {
            // The name that `permissions` had once.
            if key == "yolo" {
                continue;
            }
            let Some(s) = settings::find(key) else {
                // A newer cheaphand may know it, so it is no reason not to start.
                notes.push(format!(
                    "There is no setting {key:?}, so that line of {} does nothing.",
                    path.display()
                ));
                continue;
            };
            if !v.is_null() {
                s.check(v).map_err(|e| bad(e.to_string()))?;
            }
        }
        let v = Value::Object(raw);
        let expand = |p: &str| expand_home(p, &user_home);
        let number = |s: &Setting, low: u64, high: u64| {
            let n = if v.at(s.key).is_null() {
                s.default.parse().unwrap_or_default()
            } else {
                v.num(s.key)
            };
            n.clamp(low, high)
        };
        let get = |key: &str| settings::find(key);
        let num = |key: &str, low: u64, high: u64| get(key).map_or(low, |s| number(s, low, high));
        let flag = |key: &str| {
            v.at(key)
                .as_bool()
                .unwrap_or_else(|| get(key).is_some_and(|s| s.default == "true"))
        };
        let named = |key: &str| {
            let own = v.text(key);
            if own.is_empty() {
                get(key).map_or("", |s| s.default)
            } else {
                own
            }
            .to_owned()
        };
        let permissions = match (v.text("permissions"), v.flag("yolo")) {
            ("", true) => Permissions::All,
            ("", false) => Permissions::Ask,
            (name, _) => name
                .parse()
                .map_err(|e| bad(format!("\"permissions\": {e}")))?,
        };
        Ok(Self {
            model: named("model"),
            effort: named("effort"),
            mode: named("mode")
                .parse()
                .map_err(|e| bad(format!("\"mode\": {e}")))?,
            permissions,
            allow: v.texts("allow"),
            ask: v.texts("ask"),
            deny: v.texts("deny"),
            autopilot_turns: num("autopilot_turns", 0, 10_000),
            goal_turns: num("goal_turns", 0, 10_000),
            most_credits: num("most_credits", 0, 1_000_000),
            keep_warm: flag("keep_warm"),
            plan_model: named("plan_model"),
            judge_model: named("judge_model"),
            questions: flag("questions"),
            sandbox: flag("sandbox"),
            move_sessions: flag("move_sessions"),
            sandbox_network: flag("sandbox_network"),
            bash_timeout: num("bash_timeout", 1, 86_400),
            output_limit: num("output_limit", 1000, 1_000_000) as usize,
            compact: flag("compact"),
            compact_rules: CompactRules::read(v.text("compact_at"), &v.texts("compact_rules"))
                .map_err(|e| bad(e.to_string()))?,
            compact_keep: named("compact_keep"),
            agents: flag("agents"),
            agent_depth: num("agent_depth", 1, DEEPEST),
            tools: v.texts("tools"),
            skill_dirs: v.texts("skill_dirs").iter().map(|d| expand(d)).collect(),
            plugins: v.texts("plugins").iter().map(|d| expand(d)).collect(),
            plugins_off: v.texts("plugins_off"),
            skills_off: v.texts("skills_off"),
            trusted: v.texts("trusted").iter().map(PathBuf::from).collect(),
            mcp: v.at("mcp_servers").clone(),
            mcp_runs: named("mcp_runs"),
            mcp_listed: flag("mcp_listed"),
            servers_off: ServersOff::read(&v),
            provider: v.at("provider").clone(),
            runtime: expand(v.text("runtime")),
            prompt_file: expand(v.text("prompt_file")),
            profile: named("profile"),
            profile_rules: read_rules(&v.texts("profile_rules")).map_err(bad)?,
            uses: v
                .texts("use_config")
                .iter()
                .filter_map(|n| Tool::of(n))
                .collect(),
            theirs: Theirs::of(&Env::default(), &user_home),
            snapshots: flag("snapshots"),
            notes,
            home,
            user_home,
            raw: v,
        })
    }

    /// Takes over what the programs in use say of new sessions, where neither the user's own settings
    /// nor the project's do. A model that Copilot is known not to have isn't taken.
    /// Tells what was taken over.
    pub(crate) fn borrow_settings(&mut self, lent: &[Lent], of: &[Tool]) -> Borrowed {
        let before = self.clone();
        let known = crate::profile::load_sizes(&self.home);
        let there = |m: &str| {
            let (name, _) = crate::core::tier_of(m);
            !m.is_empty() && (known.is_empty() || known.contains_key(name))
        };
        // The names are Copilot's, and another provider has its own.
        let copilots = self.provider.is_null();
        if copilots
            && self.model.is_empty()
            && let Some(l) = lent.iter().find(|l| there(&l.model))
        {
            self.model.clone_from(&l.model);
            if self.effort.is_empty() {
                self.effort.clone_from(&l.effort);
            }
        }
        if copilots
            && self.plan_model.is_empty()
            && let Some(l) = lent.iter().find(|l| there(&l.plan_model))
        {
            self.plan_model = [l.plan_model.as_str(), &l.plan_effort]
                .join(" ")
                .trim()
                .to_owned();
        }
        if self.raw.at("mode").is_null()
            && let Some(mode) = lent.iter().find_map(|l| l.mode)
        {
            self.mode = mode;
        }
        Borrowed {
            model: { Some(&self.model) }
                .filter(|m| **m != before.model)
                .cloned(),
            mode: Some(self.mode).filter(|m| *m != before.mode),
            mode_of: { lent.iter().position(|l| l.mode.is_some()) }
                .and_then(|i| of.get(i).copied()),
            own_mode: before.mode,
            own_plan_model: before.plan_model,
        }
    }

    /// Whether `dir`, or a folder above it, is trusted, by whatever path either is named. A link in
    /// a trusted folder that leads out of it isn't.
    pub fn trusts(&self, dir: &Path) -> bool {
        let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
        let there = real(dir);
        self.trusted.iter().any(|t| there.starts_with(real(t)))
    }

    /// Trusts `dir` from now on, keeping everything else in the file.
    pub fn trust(&mut self, dir: &Path) -> Result<(), ConfigError> {
        if self.trusts(dir) {
            return Ok(());
        }
        self.trusted.push(dir.to_owned());
        self.change_key("trusted", |now| {
            let mut list = now.as_array().cloned().unwrap_or_default();
            list.push(json!(dir.display().to_string()));
            json!(list)
        })
    }

    /// Writes one setting into the file, or takes it out when `value` is null, leaving the others
    /// as they are. A file that can't be read as settings is left alone.
    pub fn save_key(&self, key: &str, value: Value) -> Result<(), ConfigError> {
        self.change_key(key, |_| value)
    }

    /// Makes one setting what `change` makes of its value in the file, which is null for none.
    /// Others who change the file wait until this is done.
    pub(crate) fn change_key(
        &self,
        key: &str,
        change: impl FnOnce(&Value) -> Value,
    ) -> Result<(), ConfigError> {
        make_home(&self.home);
        let _held = hold(&self.home);
        // The file may be a link into a folder of dotfiles, which has to stay one.
        let path = fs::canonicalize(self.path()).unwrap_or_else(|_| self.path());
        let mut all = read_object(&path)?.unwrap_or_default();
        let value = change(all.get(key).unwrap_or(&Value::Null));
        if value.is_null() {
            all.shift_remove(key);
        } else {
            all.insert(key.to_owned(), value);
        }
        let mut out = serde_json::to_string_pretty(&all).unwrap_or_default();
        out.push('\n');
        write_whole(&path, &out).map_err(|source| ConfigError::Write { path, source })
    }

    /// The key of the provider, read from the variable that `api_key_env` names.
    pub(crate) fn provider_key(&self, env: &Env) -> Result<Option<String>, ConfigError> {
        let name = self.provider.text("api_key_env");
        if name.is_empty() {
            return Ok(None);
        }
        env.get(name)
            .cloned()
            .map(Some)
            .ok_or_else(|| ConfigError::Bad {
                path: self.path(),
                why: format!(
                    "the environment variable {name}, which holds the provider's key, isn't set"
                ),
            })
    }
}

/// The JSON object in a file, or nothing when there is no such file.
pub(crate) fn read_object(path: &Path) -> Result<Option<Map<String, Value>>, ConfigError> {
    let bad = |why: String| ConfigError::Bad {
        path: path.to_owned(),
        why,
    };
    let text = match fs::read(path) {
        Ok(b) => String::from_utf8(b).map_err(|_| bad("it isn't UTF-8 text".to_owned()))?,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(bad(format!("it can't be read: {e}"))),
    };
    match serde_json::from_str(&text) {
        Ok(Value::Object(o)) => Ok(Some(o)),
        Ok(_) => Err(bad("it has to be a JSON object".to_owned())),
        Err(e) => Err(bad(format!("it isn't valid JSON: {e}"))),
    }
}

/// Keeps others from changing the settings and the kept rules while it lives. Two sessions may do
/// so at once, and neither may lose what the other wrote.
pub(crate) fn hold(home: &Path) -> Option<File> {
    let lock = File::create(home.join("settings.lock")).ok()?;
    lock.lock().ok()?;
    Some(lock)
}

/// Writes a file of cheaphand's own, so that a crash leaves either the old text or the new. Only
/// its user may read it, unless it is there already and they had it otherwise.
///
/// # Errors
/// If it can't be written.
pub fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    put_whole(path, text, 0o600, || true).map(drop)
}

/// Writes a file of the user's in the same way, unless `still` says at the last moment that it
/// isn't what it was. Then it stays, and the answer is `false`.
///
/// # Errors
/// If it can't be written.
pub fn replace_file(path: &Path, text: &str, still: impl FnOnce() -> bool) -> io::Result<bool> {
    put_whole(path, text, 0o666, still)
}

fn put_whole(path: &Path, text: &str, mode: u32, still: impl FnOnce() -> bool) -> io::Result<bool> {
    static LAST: AtomicU64 = AtomicU64::new(0);
    // A link goes on leading to it.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let was = fs::metadata(&path).ok();
    if was.is_some() {
        // One that may not be written to stays.
        File::options().write(true).open(&path)?;
    }
    let n = LAST.fetch_add(1, Ordering::Relaxed);
    let mut near = path.as_os_str().to_owned();
    near.push(format!(".{}.{n}.new", std::process::id()));
    let near = PathBuf::from(near);
    let new = File::options()
        .write(true)
        .create_new(true)
        .mode(was.as_ref().map_or(mode, |_| 0o600))
        .open(&near);
    // Another file under its name can't be what a second name, or another user, has of it. Nor can
    // there be one where the folder takes none.
    let same = |m: &Metadata| {
        let new = new.as_ref().ok().and_then(|f| f.metadata().ok());
        m.is_file()
            && m.nlink() == 1
            && new.is_some_and(|n| (n.uid(), n.gid()) == (m.uid(), m.gid()))
    };
    if path.is_symlink() || was.as_ref().is_some_and(|m| !same(m)) {
        let _ = new.map(|_| fs::remove_file(&near));
        return Ok(still() && fs::write(&path, text).map(|()| true)?);
    }
    let wrote = new.and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        if let Some(m) = was {
            f.set_permissions(m.permissions())?;
        }
        Ok(still() && fs::rename(&near, &path).map(|()| true)?)
    });
    if !matches!(wrote, Ok(true)) {
        let _ = fs::remove_file(&near);
    }
    wrote
}

pub(crate) fn expand_home(p: &str, home: &Path) -> PathBuf {
    match p.strip_prefix('~') {
        Some("") => home.to_owned(),
        Some(rest) if rest.starts_with('/') => home.join(&rest[1..]),
        _ => PathBuf::from(p),
    }
}

/// The folders in cheaphand's own with conversations, their files and what commands printed.
const PRIVATE: [&str; 5] = ["sessions", "pulls", "received", "snapshots", "logs"];

/// Makes cheaphand's folder, which only its user may read: it holds conversations and output.
pub fn make_home(home: &Path) {
    let make = |dir: &Path| {
        // One that can't be made shows when it is used.
        let _ = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir);
    };
    // One that is there keeps its mode, but not the folders in it that are cheaphand's own.
    make(home);
    make(&home.join("sessions"));
    for dir in PRIVATE.map(|d| home.join(d)) {
        if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && m.mode() & 0o077 != 0) {
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(home: &Path) -> Env {
        Env::from([
            ("CHEAPHAND_HOME".into(), home.display().to_string()),
            ("HOME".into(), "/home/me".into()),
        ])
    }

    #[test]
    fn changes_at_the_same_time_all_stay() {
        let t = tempfile::tempdir().unwrap();
        let env = [("CHEAPHAND_HOME".to_owned(), t.path().display().to_string())].into();
        let c = Config::load(&env).unwrap();
        std::thread::scope(|s| {
            for i in 0..24 {
                let c = &c;
                s.spawn(move || c.save_key(&format!("own_{i}"), json!(i)).unwrap());
            }
        });
        let now = Config::load(&env).unwrap();
        assert_eq!(now.raw.as_object().unwrap().len(), 24);
    }

    #[test]
    fn a_missing_file_gives_the_defaults() {
        let t = tempfile::tempdir().unwrap();
        let c = Config::load(&env(t.path())).unwrap();
        assert_eq!(
            (c.bash_timeout, c.compact, c.permissions, c.mode),
            (120, true, Permissions::Ask, AgentMode::Chat)
        );
        assert!(c.notes.is_empty() && c.compact_rules.is_default());
    }

    #[test]
    fn a_bad_value_is_refused_and_an_unknown_key_noted() {
        let t = tempfile::tempdir().unwrap();
        let put = |s: &str| fs::write(t.path().join("config.json"), s).unwrap();
        put(r#"{"bash_timeout": "long"}"#);
        assert!(
            Config::load(&env(t.path()))
                .unwrap_err()
                .to_string()
                .contains("\"bash_timeout\" has to be a whole number")
        );
        put(r#"{"permissions": "maybe"}"#);
        assert!(Config::load(&env(t.path())).is_err());
        put(r#"{"from_the_future": 1, "yolo": true, "skill_dirs": ["~/s"]}"#);
        let c = Config::load(&env(t.path())).unwrap();
        assert_eq!((c.notes.len(), c.permissions), (1, Permissions::All));
        assert_eq!(c.skill_dirs, [PathBuf::from("/home/me/s")]);
    }

    #[test]
    fn saving_a_setting_keeps_the_others_in_their_order() {
        let t = tempfile::tempdir().unwrap();
        fs::write(
            t.path().join("config.json"),
            r#"{"model": "a", "x": 1, "effort": "low"}"#,
        )
        .unwrap();
        let mut c = Config::load(&env(t.path())).unwrap();
        c.save_key("model", json!("b")).unwrap();
        c.save_key("effort", Value::Null).unwrap();
        c.trust(Path::new("/w")).unwrap();
        let text = fs::read_to_string(c.path()).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap().to_string(),
            r#"{"model":"b","x":1,"trusted":["/w"]}"#
        );
        assert!(c.trusts(Path::new("/w/deep")) && !c.trusts(Path::new("/w2")));
    }

    #[test]
    fn a_project_adds_rules_but_not_freedom() {
        let t = tempfile::tempdir().unwrap();
        fs::write(
            t.path().join("config.json"),
            r#"{"allow": ["bash(ls:*)"], "model": "mine"}"#,
        )
        .unwrap();
        let root = t.path().join("p");
        fs::create_dir_all(root.join(".cheaphand")).unwrap();
        let theirs = r#"{"allow": ["bash(make:*)"], "model": "theirs", "permissions": "all", "compact_at": "60%"}"#;
        fs::write(root.join(".cheaphand/config.json"), theirs).unwrap();
        let c = Config::load(&env(t.path())).unwrap().in_project(&root);
        assert_eq!(c.allow, ["bash(make:*)", "bash(ls:*)"]);
        assert_eq!(
            (c.model.as_str(), c.permissions),
            ("mine", Permissions::Ask)
        );
        assert!(!c.compact_rules.is_default());
        assert!(c.notes[0].contains("sets \"permissions\""), "{:?}", c.notes);
    }

    #[test]
    fn a_file_is_written_whole_and_stays_what_it_was() {
        let t = tempfile::tempdir().unwrap();
        let at = |n: &str| t.path().join(n);
        let mode = |n: &str| fs::metadata(at(n)).unwrap().mode() & 0o777;
        let set = |n: &str, m: u32| {
            fs::set_permissions(at(n), fs::Permissions::from_mode(m)).unwrap();
        };
        let text = |n: &str| fs::read_to_string(at(n)).unwrap();
        // Cheaphand's own are only for its user, unless they had it otherwise.
        write_whole(&at("own"), "1").unwrap();
        assert_eq!(mode("own"), 0o600);
        set("own", 0o640);
        write_whole(&at("own"), "2").unwrap();
        assert_eq!((mode("own"), text("own").as_str()), (0o640, "2"));
        // The user's keep their mode, their links and their second names.
        fs::write(at("run"), "1").unwrap();
        set("run", 0o755);
        std::os::unix::fs::symlink("run", at("link")).unwrap();
        assert!(replace_file(&at("link"), "2", || true).unwrap());
        assert!(at("link").is_symlink());
        assert_eq!((mode("run"), text("run").as_str()), (0o755, "2"));
        fs::hard_link(at("run"), at("second")).unwrap();
        replace_file(&at("run"), "3", || true).unwrap();
        assert_eq!(text("second"), "3");
        assert!(replace_file(Path::new("/dev/null"), "3", || true).unwrap());
        assert!(!Path::new("/dev/null").is_file());
        // What isn't as it was at the last moment stays, and nothing lies around.
        assert!(!replace_file(&at("own"), "9", || false).unwrap());
        assert_eq!(text("own"), "2");
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 4);
    }

    #[test]
    fn what_holds_conversations_is_closed_to_others() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        fs::create_dir_all(home.join("sessions/1")).unwrap();
        fs::create_dir_all(home.join("pulls")).unwrap();
        fs::create_dir_all(home.join("skills")).unwrap();
        for d in ["", "sessions", "pulls", "skills"] {
            fs::set_permissions(home.join(d), fs::Permissions::from_mode(0o755)).unwrap();
        }
        make_home(&home);
        let mode = |d: &str| fs::metadata(home.join(d)).unwrap().mode() & 0o777;
        assert_eq!(
            ["", "sessions", "pulls", "skills"].map(mode),
            [0o755, 0o700, 0o700, 0o755]
        );
    }

    #[test]
    fn a_folder_is_trusted_by_any_path_to_it() {
        let t = tempfile::tempdir().unwrap();
        let (real, link) = (t.path().join("real"), t.path().join("link"));
        fs::create_dir_all(real.join("in")).unwrap();
        fs::create_dir(t.path().join("other")).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let env = [("CHEAPHAND_HOME".to_owned(), t.path().display().to_string())].into();
        let mut c = Config::load(&env).unwrap();
        for by in [&real, &link] {
            c.trusted = vec![by.clone()];
            assert!(c.trusts(&real.join("in")) && c.trusts(&link.join("in")));
            assert!(!c.trusts(&t.path().join("other")) && !c.trusts(t.path()));
        }
    }
}
