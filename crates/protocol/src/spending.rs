use std::ops::AddAssign;

use serde::{Deserialize, Serialize};

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
fn is_none(n: &u64) -> bool {
    *n == 0
}

/// What requests to models took. Nothing in it is an estimate: tokens and credits are what the
/// answers to the requests said.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tally {
    pub requests: u64,
    /// The requests of these that no cost was told of. What they took is in no sum here.
    #[serde(skip_serializing_if = "is_none")]
    pub untold: u64,
    pub input: u64,
    pub output: u64,
    /// Those of the input that came from a cache.
    #[serde(skip_serializing_if = "is_none")]
    pub cached: u64,
    /// Billionths of an AI credit.
    #[serde(skip_serializing_if = "is_none")]
    pub nano: u64,
}

impl Tally {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Billionths of an AI credit, or nothing where no request had its cost told, which is no zero.
    pub fn credits(&self) -> Option<u64> {
        (self.requests > self.untold).then_some(self.nano)
    }
}

impl AddAssign for Tally {
    fn add_assign(&mut self, b: Self) {
        self.requests += b.requests;
        self.untold += b.untold;
        self.input += b.input;
        self.output += b.output;
        self.cached += b.cached;
        self.nano = self.nano.saturating_add(b.nano);
    }
}

/// What was used, by what it was for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Parts {
    /// The conversation itself.
    pub talk: Tally,
    #[serde(skip_serializing_if = "Tally::is_empty")]
    pub agents: Tally,
    #[serde(skip_serializing_if = "Tally::is_empty")]
    pub compacting: Tally,
    /// The second model that looks at commands, and what asks whether a goal is met.
    #[serde(skip_serializing_if = "Tally::is_empty")]
    pub checks: Tally,
    /// What kept the conversation in the provider's cache while tools worked.
    #[serde(skip_serializing_if = "Tally::is_empty")]
    pub warming: Tally,
}

impl Parts {
    /// Without what stands with each summary by itself.
    pub fn but_compacting(&self) -> Tally {
        Self {
            compacting: Tally::default(),
            ..*self
        }
        .total()
    }

    pub fn total(&self) -> Tally {
        let mut t = self.talk;
        t += self.agents;
        t += self.compacting;
        t += self.checks;
        t += self.warming;
        t
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelUse {
    pub model: String,
    #[serde(flatten)]
    pub used: Tally,
}

/// A sub-agent, and what it used itself, without those that it started.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentUse {
    /// The call that started it, and the one that started the sub-agent whose call that is.
    pub call: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub above: String,
    pub task: String,
    pub model: String,
    #[serde(flatten)]
    pub used: Tally,
}

/// Other sessions, and what they used: a chat beside this one, or those under it together.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionUse {
    pub session: String,
    pub title: String,
    /// `side` or `intent`.
    pub how: String,
    #[serde(flatten)]
    pub used: Tally,
}

/// What a session used, answered to [`crate::Command::Usage`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spending {
    /// Since the last message of the user's.
    pub turn: Parts,
    pub session: Parts,
    /// The chats beside it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<SessionUse>,
    /// All of that, the chats too, by model, what took most first.
    pub models: Vec<ModelUse>,
    /// Its sub-agents in the order they were started, each followed by its own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<AgentUse>,
    /// How many sessions stand under it in the tree, and what they used. That is in no other sum.
    #[serde(skip_serializing_if = "is_none")]
    pub under: u64,
    #[serde(skip_serializing_if = "Tally::is_empty")]
    pub below: Tally,
    /// The models are a provider's, which tells of no credits.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own_provider: bool,
    /// It is older than this count, which has nothing of what it used before.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partly: bool,
}

impl Spending {
    /// The session with the chats beside it.
    pub fn total(&self) -> Tally {
        let mut t = self.session.total();
        for b in &self.beside {
            t += b.used;
        }
        t
    }
}
