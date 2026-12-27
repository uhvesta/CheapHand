//! Plugins: folders in the format of Copilot CLI, Claude Code and the Agent Plugins specification,
//! which bundle skills, sub-agents, slash commands, MCP servers and hooks, and may bring profiles
//! and tools for cheaphand as well. This file only reads them; each part then goes the way of the
//! user's own.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::config::Config;
use crate::json::Json;
use crate::profile::Ways;
use crate::skills::{Skill, collect_skills, names_in, read_skill, split_front};
use crate::text::{first_line, one_line, plural};
use crate::theirs::strict;

/// A sub-agent with instructions of its own, from a Markdown file with front matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentKind {
    pub name: String,
    pub description: String,
    /// The model it runs on, or empty for the session's.
    pub model: String,
    pub prompt: String,
    pub path: PathBuf,
    /// The MCP servers that its list of tools names, each with a tool or `*`. `None` without such a
    /// list, or where all of them are on it.
    pub servers: Option<Vec<(String, String)>>,
}

/// The MCP servers among the names of tools, as CheapHand, Copilot CLI and Claude Code write them.
fn servers_among(tools: &[String]) -> Option<Vec<(String, String)>> {
    let names = { tools.iter() }.flat_map(|t| t.split([',', ' ', '[', ']', '"', '\'']));
    let names: Vec<_> = names.filter(|t| !t.is_empty()).collect();
    if names.is_empty() || names.iter().any(|t| ["*", "mcp"].contains(t)) {
        return None;
    }
    let one = |t: &&str| {
        let (server, tool) = match t.strip_prefix("mcp__") {
            Some(t) => t.split_once("__").unwrap_or((t, "*")),
            None => t.split_once('/')?,
        };
        Some((server.to_owned(), tool.to_owned()))
    };
    Some(names.iter().filter_map(one).collect())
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
    /// The program that it is set up in, where that isn't cheaphand.
    pub theirs: &'static str,
    pub skills: Vec<Skill>,
    pub agents: Vec<AgentKind>,
    pub prompts: Vec<Prompt>,
    pub mcp: Map<String, Value>,
    /// Its hook settings, each a whole file.
    pub hooks: Vec<Value>,
    /// The files with hooks that can't be read.
    pub unread: Vec<String>,
    /// Its profiles and tools.
    pub ways: Ways,
    /// It has programs of its own in `bin/`, which commands find by name.
    pub bin: bool,
    /// Where its programs may keep things, if they ask for such a folder.
    pub data: Option<PathBuf>,
    /// The plugins it says it can't do without.
    pub needs: Vec<String>,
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
            (self.ways.drafts.len(), "profile"),
            (self.ways.tools.len(), "tool"),
            (self.mcp.len(), "MCP server"),
            (self.hooks.len(), "hook file"),
            (usize::from(self.bin), "folder of programs"),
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

    /// Whether it holds programs that run as the user without asking.
    pub fn runs(&self) -> bool {
        !self.hooks.is_empty() || !self.mcp.is_empty()
    }
}

/// Where a plugin may keep its manifest, the first that is there wins.
pub(crate) const MANIFESTS: [&str; 4] = [
    ".plugin/plugin.json",
    "plugin.json",
    ".github/plugin/plugin.json",
    ".claude-plugin/plugin.json",
];
/// The same for one of Antigravity.
pub(crate) const AGYS_MANIFESTS: [&str; 2] = [".antigravity-plugin/plugin.json", "plugin.json"];
/// Where the Agent Plugins format keeps what only Copilot reads.
const COPILOT: &str = "com.github.copilot";
/// The names under which plugins know their own folder.
pub(crate) const ROOT_VARS: [&str; 3] =
    ["COPILOT_PLUGIN_ROOT", "CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT"];
/// The names under which they know the folder for what they keep.
pub(crate) const DATA_VARS: [&str; 3] =
    ["COPILOT_PLUGIN_DATA", "CLAUDE_PLUGIN_DATA", "PLUGIN_DATA"];
/// In a manifest that cheaphand wrote: what isn't named in it is left out.
pub(crate) const ONLY_NAMED: &str = "only_named";

/// The user's plugins, then a trusted project's, on or off. The first of a name wins.
pub(crate) fn find_plugins(
    c: &Config,
    base: &Path,
    trusted: bool,
    notes: &mut Vec<String>,
) -> Vec<Plugin> {
    let mut out = Vec::new();
    for d in &c.plugins {
        let before = out.len();
        add_plugins(&c.home, d, false, &mut out);
        if out.len() == before {
            notes.push(format!("There is no plugin in {}.", d.display()));
        }
    }
    add_plugins(&c.home, &plugins_dir(&c.home), false, &mut out);
    if trusted {
        add_plugins(&c.home, &base.join(".cheaphand/plugins"), true, &mut out);
    }
    out
}

pub fn plugins_dir(home: &Path) -> PathBuf {
    home.join("plugins")
}

/// Adds the plugin at `dir`, or else those in the folders under it.
fn add_plugins(home: &Path, dir: &Path, project: bool, out: &mut Vec<Plugin>) {
    let found = match read_plugin(home, dir) {
        Some(p) => vec![p],
        None => names_in(dir)
            .iter()
            .filter_map(|n| read_plugin(home, &dir.join(n)))
            .collect(),
    };
    for p in found {
        if !out.iter().any(|x| x.name == p.name) {
            out.push(Plugin { project, ..p });
        }
    }
}

/// What the names in a plugin's files stand for.
struct Vars {
    root: String,
    data: String,
    /// The options that the manifest asks the user for.
    options: Value,
}

impl Vars {
    /// `text` with the plugin's folders written out. Its options are looked for in the environment,
    /// where Claude Code has them for hooks. In JSON a path stands inside a text, so it is escaped
    /// as one.
    fn fill(&self, text: &str, json: bool) -> String {
        let mut out = text.to_owned();
        for (names, to) in [(ROOT_VARS, &self.root), (DATA_VARS, &self.data)] {
            let to = if json {
                json!(to).to_string().trim_matches('"').to_owned()
            } else {
                to.clone()
            };
            for name in names {
                out = out.replace(&format!("${{{name}}}"), &to);
            }
        }
        const OPTION: &str = "${user_config.";
        while let Some(at) = out.find(OPTION) {
            let Some(len) = out[at..].find('}') else {
                break;
            };
            let key = out[at + OPTION.len()..at + len].to_owned();
            let given = self.options.at(&key).at("default");
            let given = given.as_str().map_or_else(
                || (given.is_number() || given.is_boolean()).then(|| given.to_string()),
                |s| Some(s.to_owned()),
            );
            let given = given.filter(|g| !g.contains(['}', '"', '\\', '$']));
            let given = given.map(|g| format!(":-{g}")).unwrap_or_default();
            let name = key.to_uppercase();
            out.replace_range(
                at..=at + len,
                &format!("${{CLAUDE_PLUGIN_OPTION_{name}{given}}}"),
            );
        }
        out
    }

    fn read(&self, path: &Path) -> Value {
        let text = fs::read_to_string(path).unwrap_or_default();
        serde_json::from_str(&strict(&self.fill(&text, true))).unwrap_or(Value::Null)
    }
}

/// The path that a plugin names in itself, unless it leads out of it, or to what Git keeps there,
/// which isn't a part of it and which trust doesn't look at.
fn within(root: &Path, name: &str) -> Option<PathBuf> {
    let at = root.join(name.trim_start_matches("./"));
    let real = fs::canonicalize(&at).ok()?;
    let own = real.strip_prefix(fs::canonicalize(root).ok()?).ok()?;
    let git = own.components().any(|c| c.as_os_str() == ".git");
    (!git).then_some(at)
}

/// One path or a list of them.
fn paths(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(l) => l
            .iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

/// Reads the plugin at `root`. `home` is cheaphand's own folder, where plugins may keep things.
pub fn read_plugin(home: &Path, root: &Path) -> Option<Plugin> {
    read_by(home, root, &MANIFESTS)
}

/// Reads one of Antigravity, which keeps its servers in a file of another name, and whose hooks are
/// told of a call in other words than anybody else's.
pub(crate) fn read_antigravity(home: &Path, root: &Path) -> Option<Plugin> {
    let mut p = read_by(home, root, &AGYS_MANIFESTS)?;
    // One in the format that all share says so by its schema.
    let shared = fs::read_to_string(root.join("plugin.json"))
        .is_ok_and(|t| t.contains("agent-plugins.org/schemas"));
    let file = if shared {
        "mcp.json"
    } else {
        "mcp_config.json"
    };
    let own = json!({ONLY_NAMED: true, "mcpServers": file});
    let vars = Vars {
        root: root.display().to_string(),
        data: home.join("plugin-data").join(&p.name).display().to_string(),
        options: Value::Null,
    };
    p.mcp = plugin_servers(&own, root, &vars);
    p.hooks.clear();
    p.unread.clear();
    Some(p)
}

fn read_by(home: &Path, root: &Path, manifests: &[&str]) -> Option<Plugin> {
    let plain = |f: &&str| {
        let v: Value = serde_json::from_str(&strict(&fs::read_to_string(root.join(f)).ok()?))
            .unwrap_or(Value::Null);
        v.is_object().then_some(v)
    };
    let found = manifests
        .iter()
        .find_map(|f| Some((root.join(f), plain(f)?)));
    let lone = root.join("SKILL.md");
    if found.is_none() && !lone.exists() {
        return None;
    }
    let (manifest, first) = found.unwrap_or_default();
    let name = match first.text("name") {
        "" => root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        n => n.replace('/', "-"),
    };
    let data = home.join("plugin-data").join(&name);
    let vars = Vars {
        root: root.display().to_string(),
        data: data.display().to_string(),
        options: first.at("userConfig").clone(),
    };
    let m = vars.read(&manifest);
    let files = |key: &str, more: bool| part_paths(&m, key, more, root);
    let (hooks, unread) = plugin_hooks(&m, root, &vars);
    let mut p = Plugin {
        description: one_line(m.text("description")),
        version: m.text("version").to_owned(),
        root: root.to_owned(),
        needs: needs(&m),
        mcp: plugin_servers(&m, root, &vars),
        hooks,
        unread,
        name,
        ..Plugin::default()
    };
    p.skills.extend(
        fs::read_to_string(&lone)
            .ok()
            .and_then(|t| read_skill(&t, &p.name, &lone)),
    );
    for d in files("skills", true) {
        collect_skills(&d, 0, &mut p.skills);
    }
    for d in files("agents", false) {
        collect_agents(&d, &mut p.agents);
    }
    for d in files("commands", false) {
        collect_prompts(&d, &mut p.prompts);
    }
    named_prompts(m.at("commands"), root, &mut p.prompts);
    for s in &mut p.skills {
        s.know(&ROOT_VARS, root);
        s.know(&DATA_VARS, &data);
    }
    p.agents
        .iter_mut()
        .for_each(|a| a.prompt = vars.fill(&a.prompt, false));
    p.prompts
        .iter_mut()
        .for_each(|c| c.text = vars.fill(&c.text, false));
    for d in files("profiles", false) {
        p.ways.add_profiles(&d, true);
    }
    for d in files("tools", false) {
        p.ways.add_tools(&d, true);
    }
    p.bin = root.join("bin").is_dir();
    let asks = |v: &Value| DATA_VARS.iter().any(|n| v.to_string().contains(n));
    let kept = p.hooks.iter().any(asks)
        || Value::Object(p.mcp.clone())
            .to_string()
            .contains(&vars.data)
        || p.hooks.iter().any(|h| h.to_string().contains(&vars.data))
        || p.skills.iter().any(|s| s.knows.iter().any(|k| k.1 == data))
        || p.prompts.iter().any(|c| c.text.contains(&vars.data))
        || p.agents.iter().any(|a| a.prompt.contains(&vars.data));
    p.data = kept.then_some(data);
    p.unused = unused(&m, root);
    Some(p)
}

/// What is in the usual folders of `root`, or what `entry` names. For a plugin that has no manifest.
pub(crate) fn read_entry(home: &Path, root: &Path, name: &str, entry: &Value) -> Plugin {
    let data = home.join("plugin-data").join(name);
    let vars = Vars {
        root: root.display().to_string(),
        data: data.display().to_string(),
        options: Value::Null,
    };
    let (hooks, unread) = plugin_hooks(entry, root, &vars);
    let mut p = Plugin {
        description: one_line(entry.text("description")),
        root: root.to_owned(),
        mcp: plugin_servers(entry, root, &vars),
        hooks,
        unread,
        bin: root.join("bin").is_dir(),
        ..Plugin::default()
    };
    for d in part_paths(entry, "skills", false, root) {
        collect_skills(&d, 0, &mut p.skills);
    }
    for d in part_paths(entry, "agents", false, root) {
        collect_agents(&d, &mut p.agents);
    }
    for d in part_paths(entry, "commands", false, root) {
        collect_prompts(&d, &mut p.prompts);
    }
    for s in &mut p.skills {
        s.know(&ROOT_VARS, root);
    }
    p
}

fn needs(m: &Value) -> Vec<String> {
    let name = |v: &Value| {
        let n = v.as_str().unwrap_or(v.text("name"));
        (!n.is_empty()).then(|| n.to_owned())
    };
    m.list("dependencies").iter().filter_map(name).collect()
}

/// What it brings that cheaphand doesn't use.
fn unused(m: &Value, root: &Path) -> Vec<&'static str> {
    const PARTS: [(&str, &[&str], &str); 7] = [
        (
            "lspServers",
            &[".lsp.json", "com.github.copilot/lsp.json"],
            "language servers",
        ),
        (
            "extensions",
            &["com.github.copilot/extensions"],
            "extensions",
        ),
        ("outputStyles", &["output-styles"], "output styles"),
        ("workflows", &["workflows"], "workflows"),
        ("themes", &["themes"], "themes"),
        ("monitors", &["monitors/monitors.json"], "monitors"),
        ("channels", &[], "channels"),
    ];
    let mut out: Vec<_> = PARTS
        .iter()
        .filter(|(key, files, _)| {
            let v = m.at(key);
            // `extensions` in an Agent Plugins manifest is a client's data, not a part.
            let named = !v.is_null() && !(*key == "extensions" && v.is_object());
            let tried = !m.at("experimental").at(key).is_null();
            named || tried || files.iter().any(|f| root.join(f).exists())
        })
        .map(|p| p.2)
        .collect();
    let bundle = |f: &String| f.ends_with(".mcpb") || f.ends_with(".dxt");
    if paths(m.at("mcpServers")).iter().any(bundle) {
        out.push("MCP bundles");
    }
    out
}

/// The files and folders of one kind of part: those the manifest names, or the usual folder. With
/// `more`, the usual one counts in any case.
fn part_paths(m: &Value, key: &str, more: bool, root: &Path) -> Vec<PathBuf> {
    let v = m.at(key);
    let mut names = paths(v);
    let usual = if m.flag(ONLY_NAMED) {
        false
    } else {
        v.is_null() || more
    };
    if usual {
        names.extend([key.to_owned(), format!("{COPILOT}/{key}")]);
    }
    names.iter().filter_map(|n| within(root, n)).collect()
}

/// The commands that a manifest lists by name, each a file or its text.
fn named_prompts(v: &Value, root: &Path, out: &mut Vec<Prompt>) {
    for (name, c) in v.as_object().into_iter().flatten() {
        let path = within(root, c.text("source")).filter(|p| p.is_file());
        let text = path.as_ref().and_then(|p| fs::read_to_string(p).ok());
        let text = text.unwrap_or_else(|| c.text("content").to_owned());
        let Some(mut p) = Prompt::read(name, &text, path.as_deref().unwrap_or(root)) else {
            continue;
        };
        if !c.text("description").is_empty() {
            p.description = one_line(c.text("description"));
        }
        if !out.iter().any(|x| x.name == p.name) {
            out.push(p);
        }
    }
}

/// The usual hook files, and what the manifest names or holds itself.
/// With the files of which nobody can tell what is in them.
fn plugin_hooks(m: &Value, root: &Path, vars: &Vars) -> (Vec<Value>, Vec<String>) {
    let own = m.at("hooks");
    let mut files = vec![
        "hooks.json".to_owned(),
        "hooks/hooks.json".to_owned(),
        format!("{COPILOT}/hooks/hooks.json"),
    ];
    if m.flag(ONLY_NAMED) {
        files.clear();
    }
    let clean = |f: &String| f.trim_start_matches("./").to_owned();
    for f in paths(own).iter().map(clean) {
        if !files.contains(&f) {
            files.push(f);
        }
    }
    let mut unread = Vec::new();
    let mut out = Vec::new();
    for f in &files {
        // One that the manifest names and that isn't there, or that leads elsewhere, is missed.
        let there = root.join(f).exists() || paths(own).iter().map(clean).any(|p| p == *f);
        match within(root, f).map(|at| vars.read(&at)) {
            Some(v) if v.is_object() => out.push(v),
            None if !there => {}
            _ => unread.push(f.clone()),
        }
    }
    let inline = own
        .as_array()
        .map_or(std::slice::from_ref(own), Vec::as_slice);
    for h in inline {
        match h {
            Value::Object(_) => out.push(h.clone()),
            Value::Null | Value::String(_) => {}
            _ => unread.push("hooks".to_owned()),
        }
    }
    out.retain(|h| h.as_object().is_some_and(|o| !o.is_empty()));
    (out, unread)
}

fn plugin_servers(m: &Value, root: &Path, vars: &Vars) -> Map<String, Value> {
    let own = m.at("mcpServers");
    let mut files = vec![".mcp.json".to_owned(), "mcp.json".to_owned()];
    if m.flag(ONLY_NAMED) {
        files.clear();
    }
    files.extend(paths(own));
    let read = files
        .iter()
        .filter_map(|f| within(root, f))
        .map(|f| vars.read(&f));
    let inline = own
        .as_array()
        .map_or(std::slice::from_ref(own), Vec::as_slice);
    let mut out = Map::new();
    for v in read.chain(inline.iter().cloned()) {
        let list = if v.at("mcpServers").is_object() {
            v.at("mcpServers")
        } else {
            &v
        };
        let list = list.as_object().cloned().unwrap_or_default();
        out.extend(list.into_iter().filter(|(_, s)| s.is_object()));
    }
    for s in out.values_mut() {
        // A program in the plugin's own folder.
        if let Some(own) = s.text("command").strip_prefix("./") {
            s["command"] = json!(root.join(own).to_string_lossy());
        }
    }
    out
}

/// Folders of commands and agents may have folders in them, this deep.
const MOST_DEPTH: usize = 3;

/// The Markdown files of a folder, or `at` if it is one itself, with their names, without what
/// ends them, and their texts.
fn markdown_in(at: &Path) -> Vec<(String, String, PathBuf)> {
    let mut out = Vec::new();
    if at.is_file() {
        out.extend(markdown(at));
    } else {
        markdown_under(at, 0, &mut out);
    }
    out
}

fn markdown_under(dir: &Path, depth: usize, out: &mut Vec<(String, String, PathBuf)>) {
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    for at in names_in(dir).iter().map(|n| dir.join(n)) {
        if at.is_dir() {
            dirs.push(at);
        } else {
            files.push(at);
        }
    }
    out.extend(files.iter().filter_map(|f| markdown(f)));
    if depth < MOST_DEPTH {
        dirs.iter().for_each(|d| markdown_under(d, depth + 1, out));
    }
}

fn markdown(path: &Path) -> Option<(String, String, PathBuf)> {
    let name = path.file_name()?.to_string_lossy();
    let stem = [".agent.md", ".prompt.md", ".md"]
        .iter()
        .find_map(|end| name.strip_suffix(end))?;
    // It tells people what is in the folder.
    if stem.eq_ignore_ascii_case("readme") {
        return None;
    }
    Some((
        stem.to_owned(),
        fs::read_to_string(path).ok()?,
        path.to_owned(),
    ))
}

/// Adds the sub-agents in the Markdown files of `at`; the first of a name wins.
pub(crate) fn collect_agents(at: &Path, out: &mut Vec<AgentKind>) {
    for (stem, text, path) in markdown_in(at) {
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
                servers: servers_among(&head.words("tools")),
            });
        }
    }
}

/// Adds the slash commands in the Markdown files of `at`; the first of a name wins.
pub(crate) fn collect_prompts(at: &Path, out: &mut Vec<Prompt>) {
    for (name, text, path) in markdown_in(at) {
        if !out.iter().any(|p| p.name == name) {
            out.extend(Prompt::read(&name, &text, &path));
        }
    }
}

impl Prompt {
    /// The command in a Markdown file, unless nothing is in there to send.
    fn read(name: &str, text: &str, path: &Path) -> Option<Self> {
        let (description, body) = match split_front(text) {
            Some((head, body)) => (one_line(&head.get("description")), body),
            None => (String::new(), text.trim().to_owned()),
        };
        (!body.is_empty()).then(|| Self {
            name: name.to_owned(),
            description: if description.is_empty() {
                first_line(&body, 80)
            } else {
                description
            },
            text: body,
            path: path.to_owned(),
        })
    }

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
    fn the_servers_of_an_agent_are_those_its_tools_name() {
        let of = |head: &str| {
            let text = format!("---\n{head}\n---\n");
            servers_among(&split_front(&text).unwrap().0.words("tools"))
        };
        let some = |all: &[(&str, &str)]| {
            let own = |t: &(&str, &str)| (t.0.to_owned(), t.1.to_owned());
            Some(all.iter().map(own).collect::<Vec<_>>())
        };
        for all in ["", "tools:", "tools: \"*\"", "tools: [read, mcp]"] {
            assert_eq!(of(all), None, "{all}");
        }
        assert_eq!(of("tools: Read, Grep"), some(&[]));
        assert_eq!(
            of("tools: Read, mcp__docs__find, mcp__web"),
            some(&[("docs", "find"), ("web", "*")])
        );
        assert_eq!(of("tools: [\"read\", \"docs/*\"]"), some(&[("docs", "*")]));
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
        let p = read_plugin(t.path(), t.path()).unwrap();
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
                path: t.path().join("agents/review.md"),
                servers: None,
            }
        );
        let root = t.path().display();
        assert_eq!(
            p.mcp["s"],
            json!({"command": format!("{root}/bin/s"), "args": [format!("{root}/x")]})
        );
    }

    /// Every way in which a manifest may name its parts.
    #[test]
    fn a_manifest_names_its_parts_in_many_ways() {
        let t = tempfile::tempdir().unwrap();
        let (home, root) = (t.path().join("home"), t.path().join("kit"));
        put(
            &root,
            &[
                (
                    ".claude-plugin/plugin.json",
                    r#"{"name": "a/kit",
                        "skills": ["./one", "./more/", "../out", "./gone"],
                        "agents": ["./extra/deep/checker.md"],
                        "commands": {"say": {"source": "./extra/say.md", "description": "Says it"}, "tell": {"content": "Tell ${CLAUDE_PLUGIN_ROOT}"}, "none": {}},
                        "hooks": ["./extra/hooks.json", {"PostToolUse": []}],
                        "mcpServers": ["./extra/servers.json", "./x.mcpb", {"c": {"command": "c", "env": {"T": "${user_config.token}", "U": "${user_config.url}"}}}],
                        "userConfig": {"token": {"type": "string"}, "url": {"default": "https://x"}},
                        "dependencies": ["base", {"name": "other"}],
                        "experimental": {"themes": "./t"}}"#,
                ),
                ("skills/usual/SKILL.md", "---\ndescription: d\n---\n"),
                (
                    "one/SKILL.md",
                    "---\nname: one\n---\nSee ${CLAUDE_SKILL_DIR}/x and $CLAUDE_PLUGIN_DATA.",
                ),
                (
                    "more/two/SKILL.md",
                    "---\nname: two\nuser-invocable: false\nwhen_to_use: always\ndescription: d\n---\n",
                ),
                ("../out/x/SKILL.md", "---\nname: out\n---\n"),
                ("agents/usual.md", "---\nname: usual\n---\nX"),
                (
                    "extra/deep/checker.md",
                    "---\nname: checker\n---\nIn ${CLAUDE_PLUGIN_ROOT}.",
                ),
                ("extra/say.md", "Say it."),
                ("extra/hooks.json", r#"{"hooks": {"PreToolUse": []}}"#),
                ("hooks/hooks.json", r#"{"hooks": {"Stop": []}}"#),
                (
                    "extra/servers.json",
                    r#"{"mcpServers": {"a": {"command": "new"}, "b": {"command": "b"}}}"#,
                ),
                (".mcp.json", r#"{"mcpServers": {"a": {"command": "old"}}}"#),
                ("profiles/way.md", "---\ntools: bash\n---\nWay."),
                ("profiles/README.md", "Words."),
                ("tools/t.json", r#"{"description": "d", "command": "c"}"#),
                ("tools/package.json", r#"{"name": "x"}"#),
                ("bin/x", ""),
            ],
        );
        let p = read_plugin(&home, &root).unwrap();
        assert_eq!(p.name, "a-kit");
        let skills: Vec<_> = p.skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(skills, ["one", "two", "usual"]);
        let data = home.join("plugin-data/a-kit");
        assert_eq!(
            p.skills[0].knows,
            [
                ("CLAUDE_SKILL_DIR", root.join("one")),
                ("CLAUDE_PLUGIN_DATA", data.clone())
            ]
        );
        assert_eq!(p.data, Some(data));
        assert_eq!(
            (p.skills[1].named, p.skills[1].description.as_str()),
            (false, "d always")
        );
        assert_eq!(p.agents.len(), 1);
        assert_eq!(p.agents[0].prompt, format!("In {}.", root.display()));
        let commands: Vec<_> = p
            .prompts
            .iter()
            .map(|c| (c.name.as_str(), c.description.as_str()))
            .collect();
        assert_eq!(commands[0], ("say", "Says it"));
        assert_eq!(p.prompts[1].text, format!("Tell {}", root.display()));
        assert_eq!((commands.len(), p.hooks.len()), (2, 3));
        assert_eq!(p.mcp["a"]["command"], "new");
        assert_eq!(p.mcp.len(), 3);
        assert_eq!(
            p.mcp["c"]["env"],
            json!({"T": "${CLAUDE_PLUGIN_OPTION_TOKEN}", "U": "${CLAUDE_PLUGIN_OPTION_URL:-https://x}"})
        );
        assert_eq!(
            (p.ways.drafts.len(), p.ways.tools.len(), p.bin),
            (1, 1, true)
        );
        assert_eq!(p.ways.broken.len() + p.ways.broken_tools.len(), 0);
        assert_eq!(p.needs, ["base", "other"]);
        assert_eq!(p.unused, ["themes", "MCP bundles"]);
    }

    #[test]
    fn a_folder_that_is_a_skill_is_a_plugin() {
        let t = tempfile::tempdir().unwrap();
        assert!(read_plugin(t.path(), t.path()).is_none());
        put(t.path(), &[("SKILL.md", "---\nname: solo\n---\n")]);
        assert_eq!(
            read_plugin(t.path(), t.path()).unwrap().skills[0].name,
            "solo"
        );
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
