//! The settings one by one: what each is, what it is now and where that comes from, for front ends
//! that show and change them. [`Config`] is what a session makes of them.

use cheaphand_protocol::{SettingKind, SettingView, SettingsView};
use serde_json::{Value, json};
use thiserror::Error;

use crate::config::{Config, ConfigError, expand_home};
use crate::json::Json;
use crate::limits::CompactRules;
use crate::rules::RuleText;

#[derive(Debug)]
pub struct Setting {
    pub key: &'static str,
    pub kind: SettingKind,
    /// Its value when the file doesn't name it, as text.
    pub default: &'static str,
    /// Values to offer. Others may be allowed too.
    pub choices: &'static [&'static str],
    pub about: &'static str,
}

/// A value that a setting can't have.
#[derive(Debug, Error)]
pub enum SettingError {
    #[error("there is no setting {0:?}")]
    Unknown(String),
    #[error("{0:?} has to be {1}")]
    Kind(&'static str, &'static str),
    #[error("{0:?} has to be one of {1}")]
    Choice(&'static str, String),
    #[error("{0:?}: {1}")]
    Value(&'static str, String),
    #[error("{0:?} has more than one value inside, so edit it in the file")]
    Nested(&'static str),
    #[error("Folders are trusted with /trust or --trust")]
    Trust,
    #[error(transparent)]
    File(#[from] ConfigError),
}

/// What there is to notify of.
const NOTICES: [&str; 3] = ["done", "question", "error"];
/// Settings whose choices are all there is.
const CLOSED: [&str; 8] = [
    "background",
    "details",
    "editor_mode",
    "notify",
    "theme",
    "text_size",
    "permissions",
    "mode",
];

const fn setting(
    key: &'static str,
    kind: SettingKind,
    default: &'static str,
    choices: &'static [&'static str],
    about: &'static str,
) -> Setting {
    Setting {
        key,
        kind,
        default,
        choices,
        about,
    }
}

use SettingKind::{Flag, List, Number, Object, Text};

/// Every setting there is, the ones people change most first.
#[rustfmt::skip]
pub static SETTINGS: &[Setting] = &[
    setting("model", Text, "", &[], "The model new sessions use. Empty leaves it to Copilot. With :long behind it, for a model that has it, it holds more and costs more."),
    setting("effort", Text, "", &["low", "medium", "high"], "How hard the model thinks in new sessions, for models that offer it."),
    setting("profile", Text, "auto", &["auto", "full", "lean"], "The prompt and tools of new sessions: auto (lean for small models, full for the rest, or a profile of your own that is for the model), or a profile by name. A session keeps the one it began with."),
    setting("profile_rules", List, "", &[], "Profiles by model, the first that fits wins: 'MODEL*: lean'. The rest go by profile."),
    setting("permissions", Text, "ask", &["ask", "edits", "auto", "all", "never"], "What runs without asking in new sessions: ask (only commands that read), edits (also changes to files in the project), auto (what a second model finds to be what you asked for), all (everything), never (refuse what would need a question)."),
    setting("mode", Text, "chat", &["chat", "plan", "autopilot"], "How new sessions begin: chat, plan (look around and write a plan first) or autopilot (go on until the task is done)."),
    setting("allow", List, "", &[], "Rules for what runs without asking, such as bash(npm test:*) or server/tool."),
    setting("ask", List, "", &[], "Rules for what is always asked about."),
    setting("deny", List, "", &[], "Rules for what never runs, in every mode."),
    setting("compact", Flag, "true", &[], "Summarize a conversation that gets long, so that it can go on."),
    setting("compact_at", Text, "", &["50%", "65%", "80%"], "How full the context may get before that: a share such as 60%, or tokens such as 400k. Empty keeps the runtime's own limit."),
    setting("compact_rules", List, "", &[], "Limits by model, the first that fits wins: '>800k: 500k' for a model that holds over 800k tokens, or 'MODEL*: 60%' by its name. The rest go by compact_at."),
    setting("compact_keep", Text, "", &[], "What every summary has to keep, in your words."),
    setting("autopilot_turns", Number, "5", &[], "How often autopilot goes on by itself before it stops for you. 0 is no limit."),
    setting("goal_turns", Number, "0", &[], "How many turns a goal may take before it pauses. 0 is no limit."),
    setting("most_credits", Number, "0", &[], "How many AI credits may be used after your last word, with all sub-agents: a message, a goal, or Run for all intents together. Then the agent wraps up and says so. 0 is no limit."),
    setting("keep_warm", Flag, "true", &[], "Send a tiny request now and then while tools, commands or sub-agents work, so that the model's prompt cache lasts until they are done and the next request needn't pay for the whole conversation again. cache.toml beside this file has the times, by model."),
    setting("plan_model", Text, "", &[], "The model for plan mode; the session's own takes over again to carry the plan out. Empty plans with the session's."),
    setting("side_model", Text, "", &[], "The model that a new side chat begins with, alone or with how hard it thinks, such as NAME high. Empty takes the session's."),
    setting("judge_model", Text, "", &[], "The model that checks commands under auto. Empty takes the session's."),
    setting("notify", Text, "away", &["away", "always", "off"], "When to tell you through the terminal: while it isn't in front, always, or never."),
    setting("notify_on", List, "done, question, error", &[], "What to tell you of: done, question and error."),
    setting("notify_command", Text, "", &[], "A shell command to run as well for each notification. It gets CHEAPHAND_EVENT, CHEAPHAND_TITLE, CHEAPHAND_BODY, CHEAPHAND_CWD, CHEAPHAND_HOST (empty on this machine) and CHEAPHAND_SESSION."),
    setting("theme", Text, "auto", &["auto", "dark", "light"], "The colors. auto goes by the terminal's background."),
    setting("background", Text, "cheaphand", &["cheaphand", "terminal"], "What is behind the text in the terminal: cheaphand (a dark blue grey, or white), or what your terminal has there itself."),
    setting("colorblind", Flag, "false", &[], "Blue and orange in place of green and red."),
    setting("text_size", Text, "100", &["80", "90", "100", "110", "125", "150", "175", "200"], "How large the desktop app shows everything but the page with the changes, in percent. Ctrl or Cmd with + and - change it there."),
    setting("details", Text, "folded", &["folded", "some", "all"], "How much shows of what a tool did: folded (one line, and a click opens it), some (also a few lines of the output or the change), all."),
    setting("editor_mode", Text, "plain", &["plain", "vim"], "The keys of the message box: plain, or vim with its insert and normal mode."),
    setting("paste_pill", Number, "10", &["0", "10", "50"], "How many lines a pasted text may have before it shows as one pill that opens on a click; a hundred characters count as a line. 0 never makes one."),
    setting("show_credits", Flag, "true", &[], "Show what the session and each turn took, in AI credits, or in tokens where Copilot tells no credits. /usage has all of it either way."),
    setting("pair", Flag, "false", &[], "Show what the agent writes beside the conversation, as it writes it. /pair opens and closes that for now."),
    setting("status_command", Text, "", &[], "A shell command whose first line shows at the bottom left while nothing goes on. It gets the state of the session as JSON on its standard input, and runs when that changes."),
    setting("sandbox", Flag, "false", &[], "Keep the model's commands from writing outside the project and the temporary folder. Needs bubblewrap on Linux."),
    setting("sandbox_network", Flag, "true", &[], "Let commands in the sandbox use the network."),
    setting("questions", Flag, "true", &[], "Let the model put a question with choices to you."),
    setting("snapshots", Flag, "true", &[], "Remember the project's files before each message, so that /rewind can bring them back."),
    setting("agents", Flag, "true", &[], "Let the model hand tasks to sub-agents."),
    setting("agent_depth", Number, "3", &[], "How many levels of agents a session may start, up to 5: 1 keeps those from starting their own. However deep, six work at once. What you start yourself doesn't count."),
    setting("bash_timeout", Number, "120", &[], "Seconds a command may run when the model names no limit."),
    setting("output_limit", Number, "30000", &[], "Most bytes of a command's output the model is given."),
    setting("tools", List, "", &[], "Tools of the Copilot runtime to offer with every profile, such as web_fetch."),
    setting("skill_dirs", List, "", &[], "Folders that hold skills, besides the skills folder beside this file and the project's own."),
    setting("plugins", List, "", &[], "Paths of plugins, or of folders that hold some, besides those that /plugins has put in."),
    setting("plugins_off", List, "", &[], "Plugins that are switched off, by name. /plugins does the same."),
    setting("skills_off", List, "", &[], "Skills that are switched off, by name. /skills does the same."),
    setting("use_config", List, "", &["copilot", "claude", "agy"], "Other programs whose setup is used here too: copilot, claude or agy, for Copilot CLI, Claude Code and Antigravity. Where two have something of the same name, the first in this list has it. /use-config shows what comes along and turns it on; without that nothing is used that starts a program or runs without asking."),
    setting("machines", List, "", &[], "Other machines whose sessions show beside those here, as ssh knows them: a name of ~/.ssh/config or user@box."),
    setting("move_sessions", Flag, "false", &[], "Let sessions move between this machine and others over ssh, with their code: /move. It has to be on on both machines."),
    setting("trusted", List, "", &[], "Folders whose instructions, skills, plugins and servers may be loaded."),
    setting("prompt_file", Text, "", &[], "A file whose text replaces the prompt of every profile for sessions. To change tools as well, write a profile."),
    setting("runtime", Text, "", &[], "The path of the copilot-runtime program. Empty takes the one that cheaphand setup has put in."),
    setting("provider", Object, "", &[], "A model provider with your own key, in place of GitHub Copilot."),
    setting("mcp", Flag, "true", &[], "Use MCP servers. While this is off none starts, whatever brings it, also those that are added later. /mcp does the same."),
    setting("mcp_off", List, "", &[], "MCP servers that are switched off, by name, wherever they come from. /mcp does the same."),
    setting("mcp_runs", Text, "on_use", &["on_use", "shared", "session"], "When an MCP server runs: on_use (from the first call of one of its tools on, for that session), shared (the same, but one does for all sessions that have the same folder, environment and setup for it), or session (from the beginning of each session). Sessions that share one share all it holds, such as an open browser with its sign-ins, and what one does there the others see. \"runs\" of a server in mcp_servers says it for that one."),
    setting("mcp_listed", Flag, "false", &[], "Give the model all there is to know of every MCP tool with each request, in place of a line for each server and the rest once it asks. It costs more, and is for a model that doesn't manage to look tools up. A profile can say so for the models that it is for."),
    setting("mcp_servers", Object, "", &[], "Programs that give the model more tools: a name for each, and what starts it. cheaphand mcp add writes one."),
];

pub fn find(key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|s| s.key == key)
}

impl Setting {
    /// Whether `v` can be its value.
    pub fn check(&self, v: &Value) -> Result<(), SettingError> {
        let texts = |v: &Value| v.as_array().is_some_and(|a| a.iter().all(Value::is_string));
        let (fits, what) = match self.kind {
            Text => (v.is_string(), "text in quotes"),
            Flag => (v.is_boolean(), "true or false"),
            Number => (v.is_u64(), "a whole number"),
            List => (texts(v), "a list of texts"),
            Object => (v.is_object(), "an object"),
        };
        if !fits {
            return Err(SettingError::Kind(self.key, what));
        }
        if CLOSED.contains(&self.key) && !self.choices.contains(&v.as_str().unwrap_or_default()) {
            return Err(SettingError::Choice(self.key, self.choices.join(", ")));
        }
        let each = || v.as_array().into_iter().flatten().filter_map(Value::as_str);
        let wrong = |e: String| SettingError::Value(self.key, e);
        match self.key {
            "agent_depth"
                if !(1..=crate::config::DEEPEST).contains(&v.as_u64().unwrap_or_default()) =>
            {
                Err(wrong(format!("it can be 1 to {}", crate::config::DEEPEST)))
            }
            "notify_on" if each().any(|x| !NOTICES.contains(&x)) => {
                Err(SettingError::Choice(self.key, NOTICES.join(", ")))
            }
            "use_config" if each().any(|x| crate::theirs::Tool::of(x).is_none()) => {
                Err(SettingError::Choice(self.key, self.choices.join(", ")))
            }
            "machines" if each().any(|x| x.starts_with('-') || x.contains(char::is_whitespace)) => {
                Err(wrong(
                    "write each as ssh takes it, such as user@box".to_owned(),
                ))
            }
            "allow" | "ask" | "deny" => each()
                .try_for_each(|r| r.parse::<RuleText>().map(drop))
                .map_err(|e| wrong(e.to_string())),
            "compact_at" => CompactRules::read(v.as_str().unwrap_or_default(), &[])
                .map(drop)
                .map_err(|e| wrong(e.to_string())),
            "compact_rules" => {
                let rules: Vec<_> = each().map(str::to_owned).collect();
                CompactRules::read("", &rules)
                    .map(drop)
                    .map_err(|e| wrong(e.to_string()))
            }
            "profile_rules" => {
                let rules: Vec<_> = each().map(str::to_owned).collect();
                crate::profile::read_rules(&rules).map(drop).map_err(wrong)
            }
            _ => Ok(()),
        }
    }

    /// Reads a value as a person types it: `true`, `90`, `a, b`, or text as it is.
    pub fn parse(&self, text: &str) -> Result<Value, SettingError> {
        let t = text.trim();
        let v = match (self.kind, t) {
            (Text, _) => json!(t),
            (Flag, "true" | "on" | "yes") => json!(true),
            (Flag, "false" | "off" | "no") => json!(false),
            (Flag, _) => Value::Null,
            (Number, _) => t.parse::<u64>().map_or(Value::Null, Value::from),
            (List, _) => split_list(t).into(),
            (Object, _) => return Err(SettingError::Nested(self.key)),
        };
        self.check(&v)?;
        Ok(v)
    }

    /// A value for a person to read. Of what may hold a key, only names show.
    fn shown(&self, v: &Value) -> String {
        match (self.key, self.kind) {
            ("provider", _) => match v.text("api_key_env") {
                "" => v.text("base_url").to_owned(),
                env => format!("{}, key from ${env}", v.text("base_url")),
            },
            (_, Object) => v
                .as_object()
                .map(|o| o.keys().cloned().collect::<Vec<_>>().join(", "))
                .unwrap_or_default(),
            (_, List) => v
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            _ => v.as_str().map_or_else(|| v.to_string(), str::to_owned),
        }
    }
}

/// The parts between commas, but not those inside parentheses, as a rule may have some.
fn split_list(t: &str) -> Vec<Value> {
    let mut depth = 0usize;
    let parts = t.split(|c| {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        c == ',' && depth == 0
    });
    parts
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(Value::from)
        .collect()
}

/// The settings of the file, with no key or token in them.
pub fn describe(c: &Config) -> SettingsView {
    let one = |s: &'static Setting| {
        let own = c.raw.get(s.key).filter(|v| !v.is_null());
        SettingView {
            key: s.key.to_owned(),
            kind: s.kind,
            value: own.map_or_else(|| s.default.to_owned(), |v| s.shown(v)),
            default: s.default.to_owned(),
            set: own.is_some(),
            choices: s.choices.iter().map(|c| (*c).to_owned()).collect(),
            about: s.about.to_owned(),
        }
    };
    SettingsView {
        path: c.path().display().to_string(),
        settings: SETTINGS.iter().map(one).collect(),
    }
}

/// Changes one setting in the file; an empty `text`, or `default`, takes it out, so that the
/// default holds again.
pub fn set(c: &Config, key: &str, text: &str) -> Result<(), SettingError> {
    let s = find(key).ok_or_else(|| SettingError::Unknown(key.to_owned()))?;
    if s.key == "trusted" {
        return Err(SettingError::Trust);
    }
    let v = if matches!(text.trim(), "" | "default") {
        Value::Null
    } else {
        s.parse(text)?
    };
    // Nothing else would say why it does nothing, or why no session begins.
    if ["prompt_file", "runtime"].contains(&key)
        && let Some(path) = v.as_str()
        && !expand_home(path, &c.user_home).is_file()
    {
        let why = format!("there is no file {path}; write its whole path");
        return Err(SettingError::Value(s.key, why));
    }
    Ok(c.save_key(key, v)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_as_people_type_them() {
        let read = |key: &str, t: &str| find(key).unwrap().parse(t).map_err(|e| e.to_string());
        assert_eq!(read("snapshots", " off "), Ok(json!(false)));
        assert_eq!(read("bash_timeout", "90"), Ok(json!(90)));
        assert_eq!(
            read("allow", "bash(git add:*), files/read"),
            Ok(json!(["bash(git add:*)", "files/read"]))
        );
        assert_eq!(
            read("compact_rules", ">800k: 500k, small-*: 60%"),
            Ok(json!([">800k: 500k", "small-*: 60%"]))
        );
        assert_eq!(
            read("bash_timeout", "soon"),
            Err("\"bash_timeout\" has to be a whole number".into())
        );
        assert_eq!(
            read("theme", "pink"),
            Err("\"theme\" has to be one of auto, dark, light".into())
        );
        assert!(
            read("compact_at", "lots")
                .unwrap_err()
                .starts_with("\"compact_at\": ")
        );
        assert!(read("mcp_servers", "x").is_err());
    }

    #[test]
    fn every_default_is_a_value() {
        for s in SETTINGS.iter().filter(|s| !s.default.is_empty()) {
            assert!(s.parse(s.default).is_ok(), "{}", s.key);
        }
    }
}
