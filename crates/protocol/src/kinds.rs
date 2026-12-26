//! The kinds of chats, as a front end shows and changes them.

use serde::{Deserialize, Serialize};

/// Sessions, chats beside them, questions about a change, or what one of those goes by with some
/// models.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KindView {
    pub name: String,
    pub description: String,
    /// The kind that it is what some models get of, or its own name.
    pub kind: String,
    /// Those models: patterns, or `small`.
    pub models: Vec<String>,
    /// `chat`, `review` or `both`; of a session nothing.
    pub offered: String,
    /// What a new one begins with; empty where that is what the session has.
    pub model: String,
    pub effort: String,
    pub tools: Vec<String>,
    /// The text of the prompt, with its placeholders.
    pub prompt: String,
    /// What the prompt leaves out: `skills`, `instructions`.
    pub without: Vec<String>,
    /// All that the model is told, but for what the runtime adds.
    pub sent: String,
    /// About how many tokens that is, by what it is made of.
    pub sizes: Vec<(String, u64)>,
    /// It comes with cheaphand, a plugin or the project, so there is something to go back to.
    pub given: bool,
    /// The file it is from; empty where it comes with cheaphand.
    pub path: String,
    /// The keys that the user's own file says something for, and `prompt`.
    pub own: Vec<String>,
    /// Why it can't be used.
    pub wrong: String,
}

impl KindView {
    /// Whether it is a kind itself.
    pub fn leads(&self) -> bool {
        self.kind == self.name
    }

    /// Whether the user said something else about this than it comes with.
    pub fn says(&self, key: &str) -> bool {
        let is = |o: &String| o == key || key == "model" && o == "effort";
        self.own.iter().any(is)
    }

    /// About how many tokens go with every request.
    pub fn tokens(&self) -> u64 {
        self.sizes.iter().map(|s| s.1).sum()
    }
}

/// A tool that a kind of chat may have.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolView {
    pub name: String,
    pub about: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KindsView {
    /// Where the user's own files are.
    pub dir: String,
    pub kinds: Vec<KindView>,
    pub tools: Vec<ToolView>,
}
