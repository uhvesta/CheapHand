//! What the methods of the server take and give, besides the commands of a session.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use serde_json::Value;

use crate::{About, AgentMode, Happened, Permissions};

/// The answer to `server.info`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerInfo {
    pub version: String,
    /// Tells one build of the program from another, also when the version is the same.
    pub build: String,
    pub protocol: u64,
    pub pid: u32,
    /// How many sessions are open.
    pub sessions: usize,
}

/// A saved session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionEntry {
    pub id: String,
    pub cwd: String,
    pub title: String,
    pub model: String,
    /// When it was last used, in milliseconds of Unix time, and how long ago that is.
    pub used: u64,
    pub ago: u64,
    /// When it was begun, or 0 where nobody wrote that down.
    pub created: u64,
    /// For one that was made from another: that one's id, `fork`, `rewind`, `agent` or `handed`, and
    /// the message it stops before.
    pub from: String,
    pub how: String,
    pub at: String,
    /// The call that handed it off.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub call: String,
    /// A rewind left it behind.
    pub left: bool,
    pub open: bool,
    pub working: bool,
    /// It waits for an answer.
    pub asks: bool,
    /// Its last turn ended with an error.
    pub failed: bool,
    /// The machine that it is on, which a front end that knows several fills in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub host: String,
    /// The program that keeps it, such as `Copilot CLI`, or empty for one of cheaphand's. Opening
    /// it makes a copy to go on in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kept_by: String,
    /// Why such a one can't be opened, or empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cant: String,
    /// How near it is to the folder that was asked from: 2 for that folder, 1 for its repository.
    #[serde(skip_serializing_if = "is_far")]
    pub near: u8,
    #[serde(skip_serializing_if = "About::is_empty")]
    pub about: About,
}

fn is_far(n: &u8) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionList {
    pub sessions: Vec<SessionEntry>,
}

/// A session in which something was said that was looked for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaidIn {
    pub id: String,
    /// The place that shows it, in one line.
    pub text: String,
}

/// A file as `file.read` gives it, and what came of `file.write`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileText {
    /// Its full path.
    pub path: String,
    pub text: String,
    /// What it held, in short: to write it again only if it is still the same.
    pub stamp: String,
    /// It isn't there.
    pub gone: bool,
    /// Somebody else changed it, so that it wasn't written. The rest is as it stands now.
    pub changed: bool,
}

/// A shell of the user's own, as `shell.list` and `shell.open` give it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellInfo {
    pub id: String,
    /// The session that it was opened beside.
    pub session: String,
    pub cwd: String,
    /// What runs in it, or empty while it waits for a command.
    pub runs: String,
}

/// What `session.open` takes: a folder for a new session, or a session to resume. With neither, a
/// new session works where its `parent` does, or in a folder that is made for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenSession {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub resume: String,
    /// The pull request that a new session is about, by its address or as `owner/repo#142`. It is
    /// checked out in a folder made for the session, which works there.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pull: String,
    /// The session that a new one is to stand under. Without `cwd` it works where that one does.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent: String,
    /// The session that it is a chat beside, which is in no list and hears nothing of it. The one
    /// there is opens again.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub beside: String,
    /// What for: `side` for questions, `intent` to work out what the user wants of that session, or
    /// another kind of chat by the name of its profile.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub side: String,
    /// Not the chat there is, but another in its place.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub anew: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub effort: String,
    /// The model of the session that it is beside, and its effort, for when its kind has none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub like_model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub like_effort: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<AgentMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Permissions>,
    /// Rules for this session only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ask: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deny: Vec<String>,
    /// More folders that belong to the work.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dirs: Vec<String>,
    /// The named agent whose instructions the session follows.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// The profile to go by, in place of the settings or of the one it had.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// How often autopilot or a goal may go on by itself, in place of the settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub most_turns: Option<u64>,
    /// How many AI credits it may use for that, in place of the settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub most_credits: Option<u64>,
    /// The environment of the session: its commands get it, and the sign-in is looked for in it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Nobody is there to answer questions of the model's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unattended: bool,
    /// Of what was said before only the end is wanted, with so many things of it at least, and the
    /// rest in pages. A server that doesn't know this sends all of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<u64>,
}

/// One page of what was said in a session: what comes before the place that was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Earlier {
    pub events: Vec<Happened>,
    /// How many things there are before these.
    pub before: u64,
}

impl Earlier {
    /// It as JSON, without a tree of values between.
    pub fn text(events: &[Happened], before: u64) -> String {
        let events: Vec<_> = events.iter().map(Happened::to_json).collect();
        format!("{{\"before\":{before},\"events\":[{}]}}", events.join(","))
    }

    /// Reads that. What this version doesn't know is left out.
    pub fn read(v: Value) -> Self {
        let before = v["before"].as_u64().unwrap_or(0);
        let Value::Object(mut v) = v else {
            return Self::default();
        };
        let events = match v.remove("events") {
            Some(Value::Array(all)) => all.into_iter().filter_map(Happened::from_value).collect(),
            _ => Vec::new(),
        };
        Self { events, before }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Opened {
    pub session: String,
    /// It was open already, and what happened there comes first.
    pub joined: bool,
    /// How many events of what happened follow at once, for one that was joined.
    pub past: u64,
    /// How many turns are over that nobody has seen.
    pub turns: u64,
    /// It has an intent in the tree of them, so that is found out and worked on right there.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub intent: bool,
    /// How long the turn that runs has gone on, in milliseconds.
    pub works: u64,
    /// How many things were said before those that follow, for a client that asked for the `last`.
    #[serde(skip_serializing_if = "is_none")]
    pub before: u64,
    /// The session is still being opened, and what follows was read from its file. If it turns out to
    /// be something else, or nothing follows, the event `earlier` comes with what was said.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub glance: bool,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
const fn is_none(n: &u64) -> bool {
    *n == 0
}

/// A skill, a sub-agent or a kept message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub name: String,
    pub description: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginEntry {
    pub name: String,
    pub description: String,
    pub version: String,
    pub root: String,
    /// It comes with the project and not from the user.
    pub project: bool,
    /// What is in it, such as `2 skills, 1 hook file`.
    pub brings: String,
    /// New sessions load it.
    pub on: bool,
    /// It is in cheaphand's own folder, and can be removed.
    pub own: bool,
    /// Where it came from, if that is known. Only then can it be updated.
    pub source: String,
    /// The program that it is set up in, where that isn't cheaphand.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub theirs: String,
    /// The names of its parts.
    pub skills: Vec<String>,
    pub agents: Vec<String>,
    pub commands: Vec<String>,
    pub profiles: Vec<String>,
    pub tools: Vec<String>,
    pub mcp_servers: Vec<String>,
    /// How many files of hooks it has.
    pub hooks: usize,
    /// Parts that cheaphand has no use for.
    pub unused: Vec<String>,
}

/// The answer to `plugin.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginList {
    pub plugins: Vec<PluginEntry>,
}

/// The answer to `plugin.add`: the plugin, or what a marketplace offers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginAdded {
    pub plugin: Option<PluginEntry>,
    /// To pick from, as `NAME@SOURCE`.
    pub offers: Vec<PluginOffer>,
    /// What the user should know of it.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginOffer {
    pub name: String,
    pub description: String,
}

/// The answer to `plugin.update`, with the names of the plugins.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginsUpdated {
    pub updated: Vec<String>,
    /// There was nothing new.
    pub same: Vec<String>,
    /// These are as they were, and why.
    pub failed: BTreeMap<String, String>,
}

/// A skill, whether a session is told of it or not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
    pub path: String,
    /// New sessions have it.
    pub on: bool,
    /// The model is told of it, and may use it by itself.
    pub told: bool,
    /// The user can run it by its name.
    pub named: bool,
    /// `user`, `project`, `cheaphand` for one that comes with it, `plugin`, and the name of that, or
    /// the program that the user has its plugin in, such as `Claude Code`.
    pub from: String,
    pub plugin: String,
}

/// The answer to `skill.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillList {
    pub skills: Vec<SkillEntry>,
}

/// Another program whose setup can be used here, and what would come along.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UseEntry {
    /// `copilot`, `claude` or `agy`.
    pub name: String,
    pub title: String,
    /// Its folder, or empty where it isn't set up on this machine.
    pub at: String,
    pub on: bool,
    pub parts: Vec<UsePart>,
    /// How many of those wait for a yes.
    pub waits: usize,
    /// Stands for all that needs a yes, as it is now. It goes back with that yes.
    pub seen: String,
}

/// Something of another program's setup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsePart {
    pub kind: UseKind,
    pub name: String,
    /// What it runs, is or lacks. Keys in it are covered.
    pub about: String,
    /// The user hasn't said yes to it as it is.
    pub new: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UseKind {
    /// It starts a program, or something of the user's goes to an address.
    Runs,
    /// It lets something run without a question.
    Allows,
    /// It asks about something, or forbids it.
    Holds,
    /// Words and settings.
    #[default]
    Words,
    /// It isn't used here.
    Left,
}

impl UseKind {
    pub const ALL: [Self; 5] = [
        Self::Runs,
        Self::Allows,
        Self::Holds,
        Self::Words,
        Self::Left,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Runs => "Starts programs",
            Self::Allows => "Runs without asking",
            Self::Holds => "Is asked about or never runs",
            Self::Words => "Comes along as well",
            Self::Left => "Isn't used here",
        }
    }
}

/// The answer to `use.list` and `use.set`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UseList {
    pub programs: Vec<UseEntry>,
}

/// What a session in a folder would load.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderInfo {
    pub cwd: String,
    /// The Git repository around it, or the folder itself.
    pub root: String,
    /// For a worktree, the repository that it belongs to, whose rules hold here too.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub main: String,
    /// It was made for the session, and nobody needs to know where it is.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub space: bool,
    pub trusted: bool,
    /// Whether trust would load anything.
    pub has_files: bool,
    pub skills: Vec<Kept>,
    pub agents: Vec<Kept>,
    /// The path is empty for one that is built in.
    pub profiles: Vec<Kept>,
    /// Those of them that are kinds of chats to start beside a session.
    pub kinds: Vec<Kept>,
    pub commands: Vec<Kept>,
    pub plugins: Vec<PluginEntry>,
    /// The names of the MCP servers.
    pub mcp_servers: Vec<String>,
    /// What the user should know, such as a file that couldn't be read.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderFiles {
    pub files: Vec<String>,
}

/// What `session.archive` answers. If something under it is at work or waits for an answer,
/// nothing is done until it is asked for with `force`, and `busy` has their titles.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Archived {
    /// All that were put away or came back.
    pub sessions: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub busy: Vec<String>,
}

/// What `session.losses` answers: what would go with these sessions and is nowhere else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Losses {
    /// The folders that cheaphand made for them and that nobody else works in.
    pub folders: Vec<String>,
    pub losses: Vec<String>,
}

/// A pull request, as `pull.read` tells of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pulled {
    /// How it stands and its title: `Open · Take the coupon off once`.
    pub about: String,
    pub title: String,
    /// The commit that it was read at.
    pub head: String,
    pub diff: String,
    /// The description, by whom, and the branches.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
    pub by: String,
    pub branch: String,
    pub base: String,
    pub commits: Vec<Commit>,
}

/// A commit of a change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Commit {
    pub sha: String,
    pub by: String,
    /// In milliseconds of Unix time.
    pub at: u64,
    pub subject: String,
}

/// The changes of a checkout, as `review.diff` and `review.read` give them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reviewed {
    pub diff: String,
    pub branch: String,
    pub base: String,
    pub commits: Vec<Commit>,
    /// The checkout or the branch is gone, and this is how the change was when it was sent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

/// A pull request that is open, for a list to pick from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PullEntry {
    /// `owner/repo#142`.
    pub name: String,
    pub title: String,
    pub by: String,
    pub draft: bool,
    /// How long ago something happened in it, in milliseconds.
    pub ago: u64,
}

/// The answer to `pull.list`: the user's own that are open, and those that wait for their review.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PullList {
    pub mine: Vec<PullEntry>,
    pub reviews: Vec<PullEntry>,
}

/// A comment on a line that `pull.post` puts on GitHub: which one it is, and the text that its
/// writer saw and agreed to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PullNote {
    pub id: u64,
    pub text: String,
}
