use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// How the agent goes about a message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    /// It answers, and stops when it has nothing more to do.
    #[default]
    Chat,
    /// It looks around and writes a plan. Whatever may change something is asked about.
    Plan,
    /// It goes on by itself until the task is done or it can't go on without the user.
    Autopilot,
}

/// Which tool calls run without asking. Rules come first in every mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permissions {
    /// Commands that only read run; everything else is asked about.
    #[default]
    Ask,
    /// Also commands that only change files inside the project.
    Edits,
    /// Whatever a second model finds to be what the user asked for.
    Auto,
    /// Everything.
    All,
    /// What would be asked about is refused, for runs with nobody there.
    Never,
}

/// There is no mode of this name.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("there is no mode {name:?}; it can be {choices}")]
pub struct NoSuchMode {
    pub name: String,
    pub choices: &'static str,
}

impl AgentMode {
    pub const ALL: [Self; 3] = [Self::Chat, Self::Plan, Self::Autopilot];

    pub fn name(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Plan => "plan",
            Self::Autopilot => "autopilot",
        }
    }

    /// The one that follows when a user steps through them.
    pub fn next(self) -> Self {
        match self {
            Self::Chat => Self::Plan,
            Self::Plan => Self::Autopilot,
            Self::Autopilot => Self::Chat,
        }
    }
}

impl Permissions {
    pub const ALL: [Self; 5] = [Self::Ask, Self::Edits, Self::Auto, Self::All, Self::Never];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Edits => "edits",
            Self::Auto => "auto",
            Self::All => "all",
            Self::Never => "never",
        }
    }

    /// Whether more runs without asking than under `other`.
    pub fn looser_than(self, other: Self) -> bool {
        let rank = |p| match p {
            Self::Never => 0,
            Self::Ask => 1,
            Self::Edits => 2,
            Self::Auto => 3,
            Self::All => 4,
        };
        rank(self) > rank(other)
    }

    /// What it is called wherever a person reads it. The name is for settings and commands.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Asks first",
            Self::Edits => "Edits run",
            Self::Auto => "Auto-approve",
            Self::All => "Everything runs",
            Self::Never => "Never asks",
        }
    }

    /// What it means, in a line that goes on from its label.
    pub fn about(self) -> &'static str {
        match self {
            Self::Ask => "before anything that may change something",
            Self::Edits => "files in the folder it works in are changed without asking",
            Self::Auto => "a second model decides, and asks you when in doubt",
            Self::All => "without asking",
            Self::Never => "what would need a question is refused",
        }
    }
}

impl fmt::Display for AgentMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl fmt::Display for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for AgentMode {
    type Err = NoSuchMode;

    fn from_str(s: &str) -> Result<Self, NoSuchMode> {
        Self::ALL
            .into_iter()
            .find(|m| m.name() == s)
            .ok_or_else(|| NoSuchMode {
                name: s.to_owned(),
                choices: "chat, plan or autopilot",
            })
    }
}

impl FromStr for Permissions {
    type Err = NoSuchMode;

    fn from_str(s: &str) -> Result<Self, NoSuchMode> {
        Self::ALL
            .into_iter()
            .find(|m| m.name() == s || m.label().eq_ignore_ascii_case(s))
            .ok_or_else(|| NoSuchMode {
                name: s.to_owned(),
                choices: "ask, edits, auto, all or never",
            })
    }
}

/// What a rule says about the calls it fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Allow,
    Ask,
    Deny,
}

/// Where what the user wants of a session stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentState {
    /// There is none.
    #[default]
    None,
    /// The agent has it, it is put back word for word after a summary, and sub-agents get it.
    Pinned,
    /// It stays where it stands in the conversation, and nothing more is done with it.
    Held,
    /// The agent was told that it no longer holds. It can be had back.
    Cleared,
}

/// Where a goal stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalState {
    /// Being worked toward.
    On,
    /// It waits until the user goes on: they stopped the turn, or a limit was reached.
    Paused,
    Met,
    /// It can't be met, and `why` says why.
    Impossible,
    /// There is none.
    Off,
}
