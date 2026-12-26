//! What the methods `move.…` take and give, with which a front end moves a session from one machine
//! to another. The servers of both only know the front end, which carries everything between them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Where a session went, for the one that stays behind in the archive.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Went {
    /// What a person calls that machine.
    pub to: String,
    /// When, in milliseconds of Unix time.
    pub at: u64,
    /// What it went in, the same for all that went with it.
    pub parcel: String,
}

/// What a session is that is to go, and all that belongs to it: the answer to `move.look`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Going {
    pub session: String,
    pub title: String,
    /// The machine that it leaves: its name, its system, the user's home directory, cheaphand's
    /// folder, and the versions of cheaphand and of the Copilot runtime.
    pub host: String,
    pub system: String,
    pub home: String,
    pub folder: String,
    pub version: String,
    pub runtime: String,
    /// The session itself comes first. The others are chats beside it, and those under it.
    pub sessions: Vec<GoingSession>,
    pub roots: Vec<GoingRoot>,
    /// Files that only go along if somebody says so: Git ignores them, or keys are kept in them.
    pub asks: Vec<GoingFile>,
    /// Those that are at work or wait for an answer, by their ids. Nothing goes before that is over.
    pub busy: Vec<String>,
    /// What runs in them, and ends when they go.
    pub ends: Vec<String>,
    /// What doesn't go along in any case, each in a line.
    pub stays: Vec<String>,
    pub needs: Needs,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GoingSession {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub model: String,
    pub profile: String,
    /// It is a chat beside another one, which is in no list.
    pub beside: bool,
    /// A rewind left it behind. It goes along so that the rewind can be taken back.
    pub left: bool,
}

/// A folder that sessions work in, with the repositories in it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GoingRoot {
    pub path: String,
    /// cheaphand made it for the session.
    pub space: bool,
    /// Why its files can't go along, or nothing. Only the conversation goes then.
    pub bare: String,
    /// The folder itself comes first.
    pub plots: Vec<Plot>,
}

/// A folder whose files are kept together: a checkout of a repository, or what lies around those.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plot {
    /// Its path from the root, which itself is empty.
    pub at: String,
    pub git: Option<Checkout>,
    /// How many files go along as they are, which no commit has.
    pub files: usize,
}

/// A checkout as it stands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checkout {
    /// The remotes by name, without what one signs in with.
    pub remotes: BTreeMap<String, String>,
    /// The first commits, where there are no remotes to know the repository by.
    pub first: Vec<String>,
    /// Empty where none is checked out.
    pub branch: String,
    /// Empty where there is no commit yet.
    pub head: String,
    /// The commits that no remote has, and the files that are changed.
    pub ahead: usize,
    pub changed: usize,
    /// The last commits before it, by which one that is only behind is known.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub line: Vec<String>,
}

/// A file or folder that somebody has to decide about.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct GoingFile {
    /// Its full path. A folder ends with a slash.
    pub path: String,
    pub bytes: u64,
    /// Keys are kept in it, by its name.
    pub secret: bool,
}

/// What the sessions used, to be looked for where they go.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Needs {
    /// The model comes from a provider of the user's own.
    pub own_provider: bool,
    pub models: Vec<String>,
    pub profiles: Vec<String>,
    pub agents: Vec<String>,
    pub programs: Vec<String>,
    pub skills: Vec<String>,
    pub plugins: Vec<String>,
    pub mcp_servers: Vec<String>,
}

/// What `move.look` is asked with, and `move.pack`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Take {
    pub session: String,
    /// Without the sessions under it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub alone: bool,
    /// Without any files: only the conversations go.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub bare: bool,
    /// Those of [`Going::asks`] that go along, by their paths.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

/// How a session would stand where it goes: the answer to `move.room`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Room {
    /// Why it can't go there, or nothing.
    pub no: String,
    pub host: String,
    pub home: String,
    pub roots: Vec<RoomRoot>,
    /// What isn't there, each in a line.
    pub misses: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// A folder that isn't there yet.
    #[default]
    New,
    /// One that has nothing of its own to lose. It becomes what the other is.
    There,
    /// One that isn't there yet, as the one it would be has something of its own.
    Beside,
    /// No files go along.
    Bare,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomRoot {
    pub path: String,
    pub how: How,
    /// Why it isn't the folder that it would be.
    pub why: String,
    /// For each plot, what is there of its repository already.
    pub plots: Vec<Known>,
}

/// A repository that is there, to spare what it has.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    /// Where, or nothing.
    pub path: String,
    /// The commits that its branches end with.
    pub tips: Vec<String>,
}

/// All that goes, in one piece: the answer to `move.pack`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Parcel {
    /// The session that was asked for.
    pub session: String,
    pub id: String,
    pub bytes: u64,
    /// SHA-256 of it.
    pub sum: String,
}

/// What `move.place` answers. Nothing of it shows in the list before `move.settle`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Placed {
    /// The folder of the session that was asked for.
    pub cwd: String,
    /// What its user should know, each in a line.
    pub notes: Vec<String>,
}

/// A session that is to go from one machine to another, as both were asked about it. A front end
/// has it from its connections, which know the machines by these names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Haul {
    pub from: String,
    pub to: String,
    pub take: Take,
    pub going: Going,
    pub room: Room,
    /// Turns that aren't over are stopped, and not waited for.
    pub halt: bool,
}

/// What there is to say of a session on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leg {
    /// Its turn isn't over.
    Waiting,
    Packing,
    /// So many bytes are there, of all.
    Sending(u64, u64),
    Placing,
    /// It goes on once this machine is there again.
    Away(String),
    /// Nothing can stop it any more.
    Settling,
}
