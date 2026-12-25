use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingKind {
    Text,
    Flag,
    Number,
    List,
    Object,
}

/// A setting for a front end to show and change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingView {
    pub key: String,
    pub kind: SettingKind,
    /// Its value as text. Of what may hold a key, only names show.
    pub value: String,
    pub default: String,
    /// The file names it.
    pub set: bool,
    /// Values to offer. Others may be allowed too.
    pub choices: Vec<String>,
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsView {
    pub path: String,
    pub settings: Vec<SettingView>,
}
