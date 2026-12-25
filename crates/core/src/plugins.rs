//! Plugins: folders in the format of Copilot CLI, Claude Code and the Agent Plugins specification,
//! which bundle skills, sub-agents, slash commands, MCP servers and hooks. This file only reads
//! them; each part then goes the way of the user's own.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::config::Config;
use crate::json::Json;
use crate::skills::{Skill, collect_skills, names_in, read_skill, split_front};
use crate::text::{first_line, one_line, plural};

/// A sub-agent with instructions of its own, from a Markdown file with front matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentKind {
    pub name: String,
    pub description: String,
    /// The model it runs on, or empty for the session's.
    pub model: String,
    pub prompt: String,
    pub path: PathBuf,
}

/// A message the user keeps in a Markdown file and sends as `/name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub name: String,
    pub description: String,
    pub text: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct Plugin {
    pub name: String,
    pub description: String,
    pub version: String,
    pub root: PathBuf,
    /// It came with the project and not from the user.
    pub project: bool,
    pub skills: Vec<Skill>,
    pub agents: Vec<AgentKind>,
    pub prompts: Vec<Prompt>,
    pub mcp: Map<String, Value>,
    /// Its hook settings, each a whole file.
    pub hooks: Vec<Value>,
    /// Parts that cheaphand has no use for, by name.
    pub unused: Vec<&'static str>,
}

impl Plugin {
    /// What is in it, such as `2 skills, 1 hook file`.
    pub fn brings(&self) -> String {
        let parts = [
            (self.skills.len(), "skill"),
            (self.agents.len(), "agent"),
            (self.prompts.len(), "command"),
            (self.mcp.len(), "MCP server"),
            (self.hooks.len(), "hook file"),
        ];
        let out: Vec<_> = parts
            .iter()
            .filter(|p| p.0 > 0)
            .map(|(n, what)| plural(*n, what))
            .collect();
        if out.is_empty() {
            "nothing cheaphand uses".to_owned()
        } else {
            out.join(", ")
        }
    }
}

/// Where a plugin may keep its manifest, the first that is there wins.
const MANIFESTS: [&str; 4] = [
    ".plugin/plugin.json",
    "plugin.json",
    ".github/plugin/plugin.json",
    ".claude-plugin/plugin.json",
];
/// Where the Agent Plugins format keeps what only Copilot reads.
const COPILOT: &str = "com.github.copilot";
/// The names under which plugins know their own folder.
pub(crate) const ROOT_VARS: [&str; 3] =
    ["COPILOT_PLUGIN_ROOT", "CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT"];

/// The user's plugins, then a trusted project's. The first of a name wins.
pub(crate) fn find_plugins(
    c: &Config,
    base: &Path,
    trusted: bool,
    notes: &mut Vec<String>,
) -> Vec<Plugin> {
    let mut out = Vec::new();
    for d in &c.plugins {
        let before = out.len();
        add_plugins(d, false, &mut out);
        if out.len() == before {
            notes.push(format!("There is no plugin in {}.", d.display()));
        }
    }
    add_plugins(&plugins_dir(&c.home), false, &mut out);
    if trusted {
        add_plugins(&base.join(".cheaphand/plugins"), true, &mut out);
    }
    out
}

pub fn plugins_dir(home: &Path) -> PathBuf {
    home.join("plugins")
}

/// Adds the plugin at `dir`, or else those in the folders under it.
fn add_plugins(dir: &Path, project: bool, out: &mut Vec<Plugin>) {
    let found = match read_plugin(dir) {
        Some(p) => vec![p],
        None => names_in(dir)
            .iter()
            .filter_map(|n| read_plugin(&dir.join(n)))
            .collect(),
    };
    for p in found {
        if !out.iter().any(|x| x.name == p.name) {
            out.push(Plugin { project, ..p });
        }
    }
}

pub fn read_plugin(root: &Path) -> Option<Plugin> {
    let manifest = MANIFESTS
        .iter()
        .map(|f| read_json(&root.join(f), root))
        .find(Value::is_object);
    let lone = root.join("SKILL.md");
    if manifest.is_none() && !lone.exists() {
        return None;
    }
    let m = manifest.unwrap_or(Value::Null);
    let name = match m.text("name") {
        "" => root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        n => n.to_owned(),
    };
    let mut p = Plugin {
        description: one_line(m.text("description")),
        version: m.text("version").to_owned(),
        root: root.to_owned(),
        mcp: plugin_servers(&m, root),
        name,
        ..Plugin::default()
    };
    p.skills.extend(
        fs::read_to_string(&lone)
            .ok()
            .and_then(|t| read_skill(&t, &p.name, &lone)),
    );
    for d in part_dirs(&m, "skills", root) {
        collect_skills(&d, 0, &mut p.skills);
    }
    for d in part_dirs(&m, "agents", root) {
        collect_agents(&d, &mut p.agents);
    }
    for d in part_dirs(&m, "commands", root) {
        collect_prompts(&d, &mut p.prompts);
    }
    let hooks = m.at("hooks");
    if hooks.is_object() {
        p.hooks.push(hooks.clone());
    } else {
        let usual = [
            "hooks.json".to_owned(),
            "hooks/hooks.json".to_owned(),
            format!("{COPILOT}/hooks/hooks.json"),
        ];
        let files = hooks
            .as_str()
            .map_or(usual.to_vec(), |f| vec![f.to_owned()]);
        p.hooks.extend(
            files
                .iter()
                .map(|f| read_json(&root.join(f), root))
                .filter(Value::is_object),
        );
    }
    for (key, file, what) in [
        ("lspServers", "lsp.json", "language servers"),
        ("extensions", "extensions", "extensions"),
    ] {
        // `extensions` in an Agent Plugins manifest is a client's data, not a part.
        let named = !m.at(key).is_null() && !m.at(key).is_object();
        if named || root.join(COPILOT).join(file).exists() {
            p.unused.push(what);
        }
    }
    Some(p)
}

/// The folders of one kind of part: those the manifest names, or the usual ones.
fn part_dirs(m: &Value, key: &str, root: &Path) -> Vec<PathBuf> {
    let mut names = m
        .at(key)
        .as_str()
        .map_or_else(|| m.texts(key), |s| vec![s.to_owned()]);
    if names.is_empty() {
        names = vec![key.to_owned(), format!("{COPILOT}/{key}")];
    }
    names
        .iter()
        .map(|n| root.join(n.strip_prefix("./").unwrap_or(n)))
        .collect()
}

/// Reads JSON in which the plugin names its own folder.
fn read_json(path: &Path, root: &Path) -> Value {
    let Ok(mut text) = fs::read_to_string(path) else {
        return Value::Null;
    };
    // The path goes inside JSON strings, so it is escaped the way they are.
    let quoted = json!(root.to_string_lossy()).to_string();
    for name in ROOT_VARS {
        text = text.replace(&format!("${{{name}}}"), quoted.trim_matches('"'));
    }
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

fn plugin_servers(m: &Value, root: &Path) -> Map<String, Value> {
    let mut v = m.at("mcpServers").clone();
    if !v.is_object() {
        let files = v
            .as_str()
            .map_or(vec![".mcp.json", "mcp.json"], |f| vec![f]);
        let file = files
            .iter()
            .map(|f| read_json(&root.join(f), root))
            .find(Value::is_object)
            .unwrap_or(Value::Null);
        v = if file.at("mcpServers").is_null() {
            file
        } else {
            file["mcpServers"].clone()
        };
    }
    let mut out = v.as_object().cloned().unwrap_or_default();
    out.retain(|_, s| s.is_object());
    for s in out.values_mut() {
        // A program in the plugin's own folder.
        if let Some(own) = s.text("command").strip_prefix("./") {
            s["command"] = json!(root.join(own).to_string_lossy());
        }
    }
    out
}

/// The Markdown files of a folder with their names, without what ends them, and their texts.
fn markdown_in(dir: &Path) -> impl Iterator<Item = (String, String, PathBuf)> {
    names_in(dir).into_iter().filter_map(move |n| {
        let stem = [".agent.md", ".prompt.md", ".md"]
            .iter()
            .find_map(|end| n.strip_suffix(end))?
            .to_owned();
        let path = dir.join(&n);
        Some((stem, fs::read_to_string(&path).ok()?, path))
    })
}

/// Adds the sub-agents in the Markdown files of `dir`; the first of a name wins.
pub(crate) fn collect_agents(dir: &Path, out: &mut Vec<AgentKind>) {
    for (stem, text, path) in markdown_in(dir) {
        let Some((head, prompt)) = split_front(&text) else {
            continue;
        };
        let name = Some(head.get("name"))
            .filter(|n| !n.is_empty())
            .unwrap_or(stem);
        // `inherit` and the short names other tools use don't name a model here.
        let model = Some(head.get("model"))
            .filter(|m| m.contains('-'))
            .unwrap_or_default();
        if !out.iter().any(|a| a.name == name) {
            out.push(AgentKind {
                name,
                description: one_line(&head.get("description")),
                model,
                prompt,
                path,
            });
        }
    }
}

/// Adds the slash commands in the Markdown files of `dir`; the first of a name wins.
pub(crate) fn collect_prompts(dir: &Path, out: &mut Vec<Prompt>) {
    for (name, text, path) in markdown_in(dir) {
        let (description, body) = match split_front(&text) {
            Some((head, body)) => (one_line(&head.get("description")), body),
            None => (String::new(), text.trim().to_owned()),
        };
        if body.is_empty() || out.iter().any(|p| p.name == name) {
            continue;
        }
        let description = if description.is_empty() {
            first_line(&body, 80)
        } else {
            description
        };
        out.push(Prompt {
            name,
            description,
            text: body,
            path,
        });
    }
}

impl Prompt {
    /// The message it sends: `$ARGUMENTS` stands for what follows its name, and `$1` to `$9` for
    /// its words. Without either, what follows is added at the end.
    pub fn fill(&self, args: &str) -> String {
        let words: Vec<_> = args.split_whitespace().collect();
        let (mut out, mut used) = (String::new(), false);
        let mut rest = self.text.as_str();
        while let Some(i) = rest.find('$') {
            out.push_str(&rest[..i]);
            rest = &rest[i + 1..];
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if let Some(after) = rest.strip_prefix("ARGUMENTS") {
                out.push_str(args);
                (used, rest) = (true, after);
            } else if digits == 1 && !rest.starts_with('0') {
                // `$10` is money, not a word and a zero.
                let n = usize::from(rest.as_bytes()[0] - b'1');
                out.push_str(words.get(n).copied().unwrap_or_default());
                (used, rest) = (true, &rest[1..]);
            } else {
                out.push('$');
            }
        }
        out.push_str(rest);
        if !used && !args.is_empty() {
            out.push_str("\n\n");
            out.push_str(args);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, files: &[(&str, &str)]) {
        for (f, text) in files {
            let at = root.join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }
    }

    #[test]
    fn every_part_of_a_plugin_is_found() {
        let t = tempfile::tempdir().unwrap();
        put(
            t.path(),
            &[
                (
                    ".claude-plugin/plugin.json",
                    r#"{"name": "tools", "description": "a\nb", "lspServers": "x.json"}"#,
                ),
                ("skills/lint/SKILL.md", "---\nname: lint\n---\n"),
                (
                    "agents/review.md",
                    "---\ndescription: reviews\nmodel: inherit\n---\nLook hard.",
                ),
                ("commands/ship.md", "Ship $1 now"),
                (
                    ".mcp.json",
                    r#"{"mcpServers": {"s": {"command": "./bin/s", "args": ["${CLAUDE_PLUGIN_ROOT}/x"]}, "bad": 1}}"#,
                ),
                ("hooks/hooks.json", r#"{"hooks": {}}"#),
            ],
        );
        let p = read_plugin(t.path()).unwrap();
        assert_eq!(
            (p.name.as_str(), p.description.as_str(), p.unused.as_slice()),
            ("tools", "a b", ["language servers"].as_slice())
        );
        assert_eq!(
            p.brings(),
            "1 skill, 1 agent, 1 command, 1 MCP server, 1 hook file"
        );
        assert_eq!(
            p.agents[0],
            AgentKind {
                name: "review".into(),
                description: "reviews".into(),
                model: String::new(),
                prompt: "Look hard.".into(),
                path: t.path().join("agents/review.md")
            }
        );
        let root = t.path().display();
        assert_eq!(
            p.mcp["s"],
            json!({"command": format!("{root}/bin/s"), "args": [format!("{root}/x")]})
        );
    }

    #[test]
    fn a_folder_that_is_a_skill_is_a_plugin() {
        let t = tempfile::tempdir().unwrap();
        assert!(read_plugin(t.path()).is_none());
        put(t.path(), &[("SKILL.md", "---\nname: solo\n---\n")]);
        assert_eq!(read_plugin(t.path()).unwrap().skills[0].name, "solo");
    }

    #[test]
    fn a_command_is_filled_in() {
        let fill = |text: &str, args: &str| {
            Prompt {
                name: "n".into(),
                description: String::new(),
                text: text.into(),
                path: PathBuf::new(),
            }
            .fill(args)
        };
        assert_eq!(fill("Fix $1 in $2.$3", "a b"), "Fix a in b.");
        assert_eq!(
            fill("Do $ARGUMENTS for $10, $x", "this and that"),
            "Do this and that for $10, $x"
        );
        assert_eq!(fill("Review", "the diff"), "Review\n\nthe diff");
        assert_eq!(fill("Review", ""), "Review");
    }
}
