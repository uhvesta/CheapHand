//! What the user has set up in another program, read from its own files each time and never
//! written to. What starts a program, or lets something run without a question, has a sum by which
//! it is known whether the user has said yes to it as it is.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use cheaphand_protocol::{AgentMode, Verdict};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::cover::covered;
use super::rules::{Known, Left, Missing, Named, Rules, Source, Taken, named, told};
use super::{MOST_OF_USERS, Theirs, Tool, json_in, json_of, strict, text_in, texts_of};
use crate::config::Env;
use crate::glob::fits;
use crate::json::Json;
use crate::place::Place;
use crate::plugins::{AGYS_MANIFESTS, Plugin, ROOT_VARS, read_antigravity};
use crate::rules::RuleText;
use crate::skills::names_in;
use crate::trust::Names;

/// An MCP server, as cheaphand's own settings would have it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Server {
    pub name: String,
    pub def: Value,
    /// The project that it is for, or none for all.
    pub only: Option<PathBuf>,
}

/// A program that runs at some event, or an address that is told of it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hook {
    pub event: String,
    pub matcher: String,
    /// As the runtime takes it.
    pub run: Value,
}

/// Settings that have a counterpart here, for new sessions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Lent {
    pub model: String,
    pub effort: String,
    pub plan_model: String,
    pub plan_effort: String,
    pub mode: Option<AgentMode>,
    pub skill_dirs: Vec<PathBuf>,
    pub skills_off: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Setup {
    pub servers: Vec<Server>,
    pub hooks: Vec<Hook>,
    pub rules: Vec<Taken>,
    /// Those that are on there, with all that is in them.
    pub plugins: Vec<Plugin>,
    pub lent: Lent,
    /// What stands for `${NAME}` in its servers, before the environment.
    pub env: BTreeMap<String, String>,
    pub left: Vec<Left>,
    pub missing: Missing,
    /// The organization's rules alone let something run there.
    only_managed_rules: bool,
    /// Its hooks alone run there, or none.
    only_managed_hooks: bool,
    /// It has turned off there what the user and projects set up of these, and left it to plugins.
    only_hooks_of_plugins: bool,
    only_servers_of_plugins: bool,
}

/// The names of events that the runtime knows, as Claude Code writes them.
const EVENTS: [&str; 12] = [
    "Notification",
    "PermissionRequest",
    "PostToolUse",
    "PostToolUseFailure",
    "PreCompact",
    "PreToolUse",
    "SessionEnd",
    "SessionStart",
    "Stop",
    "SubagentStart",
    "SubagentStop",
    "UserPromptSubmit",
];

/// How long a hook of Claude Code may take where it doesn't say, in seconds. The runtime gives less.
const CLAUDES_PATIENCE: u64 = 600;

const MANY_EVENTS: &str = "there is no such event here";

/// Whether something is for what the session in `at` works in, whose folders these are.
pub(crate) fn is_for(only: Option<&PathBuf>, at: &[&Path]) -> bool {
    only.is_none_or(|o| at.iter().any(|a| *a == o))
}

/// Whether a variable or an option by this name holds a key. It may change without a question, for
/// it only opens something.
pub(crate) fn is_secret(name: &str) -> bool {
    let name = name.to_lowercase();
    const ENDS: [&str; 8] = [
        "auth",
        "authorization",
        "key",
        "passwd",
        "password",
        "pat",
        "secret",
        "token",
    ];
    { ENDS.iter() }.any(|end| name.ends_with(end))
}

fn sum(of: &Value) -> String {
    let sum = Sha256::digest(of.to_string());
    sum[..16].iter().map(|b| format!("{b:02x}")).collect()
}

impl Server {
    /// `env` is what the program itself fills in.
    pub fn sum(&self, tool: Tool, env: &BTreeMap<String, String>) -> String {
        sum(&json!([
            tool.name(),
            "server",
            self.name,
            self.only,
            as_it_starts(&self.def, env)
        ]))
    }
}

/// A server as it starts with `env`, but for the values of its keys, so that another key isn't
/// another server. One anywhere else than among its variables and headers counts, since what stands
/// there can be anything.
fn as_it_starts(def: &Value, env: &BTreeMap<String, String>) -> Value {
    let mut def = def.clone();
    for part in ["env", "headers"] {
        let all = def.get_mut(part).and_then(Value::as_object_mut);
        let key = |k: &str| is_secret(k) || (part == "headers" && k.eq_ignore_ascii_case("cookie"));
        { all.into_iter().flatten() }
            .filter(|(k, _)| key(k))
            .for_each(|(_, v)| *v = Value::Null);
    }
    fill_in(&mut def, &|name| env.get(name).cloned());
    def
}

/// A server as it is shown, with what the program fills in but for keys.
pub(crate) fn shown(def: &Value, env: &BTreeMap<String, String>) -> Value {
    let mut def = def.clone();
    let known = |n: &str| env.get(n).filter(|_| !is_secret(n)).cloned();
    fill_in(&mut def, &known);
    def
}

/// Fills in what `of` knows, and leaves the rest as it is written.
fn fill_in(v: &mut Value, of: &dyn Fn(&str) -> Option<String>) {
    match v {
        Value::String(s) => {
            *s = crate::mcp::fill(s, |name, _, whole| {
                of(name).unwrap_or_else(|| whole.to_owned())
            })
        }
        Value::Array(l) => l.iter_mut().for_each(|x| fill_in(x, of)),
        Value::Object(o) => o.values_mut().for_each(|x| fill_in(x, of)),
        _ => {}
    }
}

impl Hook {
    pub fn sum(&self, tool: Tool) -> String {
        sum(&json!([
            tool.name(),
            "hook",
            self.event,
            self.matcher,
            self.run
        ]))
    }

    /// It in a file of its own, as Claude Code and the runtime have them.
    pub fn file(&self) -> Value {
        let upper = self.event.starts_with(|c: char| c.is_uppercase());
        let one = if upper {
            json!({"matcher": self.matcher, "hooks": [self.run]})
        } else {
            let mut one = self.run.clone();
            if !self.matcher.is_empty() {
                one["matcher"] = json!(self.matcher);
            }
            one
        };
        json!({"version": 1, "hooks": {self.event.as_str(): [one]}})
    }
}

pub(crate) fn rule_sum(tool: Tool, r: &Taken) -> String {
    sum(&json!([tool.name(), "rule", r.rule, r.only]))
}

/// What of a plugin runs something, or nothing where it has only words. Its folder is another with
/// each version, so it stands there by a name.
pub(crate) fn plugin_sum(tool: Tool, p: &Plugin, env: &BTreeMap<String, String>) -> Option<String> {
    if !p.runs() && !p.bin && p.ways.tools.is_empty() {
        return None;
    }
    let servers = p.mcp.iter().map(|(n, d)| json!([n, as_it_starts(d, env)]));
    let servers: Vec<_> = servers.collect();
    let tools = p.ways.tools.iter();
    let tools: Vec<_> = tools
        .map(|t| json!([t.name, t.command, t.parameters]))
        .collect();
    let what = json!([servers, p.hooks, tools]);
    let all = json!([tool.name(), "plugin", p.name, what, programs_of(p, &what)]);
    let root = json!(p.root.display().to_string()).to_string();
    let text = all.to_string().replace(root.trim_matches('"'), "PLUGIN");
    Some(sum(&json!(text)))
}

/// The files of a plugin that run: those in its folders for that, and whatever `what` names. Each with
/// a sum of what is in it.
fn programs_of(p: &Plugin, what: &Value) -> Vec<(String, String)> {
    let mut what = what.clone();
    let root = p.root.display().to_string();
    fill_in(&mut what, &|n| ROOT_VARS.contains(&n).then(|| root.clone()));
    let mut files = Vec::new();
    for d in ["bin", "hooks", "scripts"] {
        files_below(&p.root.join(d), 0, &mut files);
    }
    crate::trust::scripts(&p.root, &what, "", &mut |n| match n {
        Names::At(f) | Names::Recipe(f) => files.extend(Some(f).filter(|f| f.is_file())),
        Names::Below(d) => files_below(&d, 0, &mut files),
        Names::Ends(end) => {
            let mut all = Vec::new();
            files_below(&p.root, 0, &mut all);
            files.extend(all.into_iter().filter(|f| f.ends_with(&end)));
        }
    });
    // One that is named may need others, so all count that hold a program.
    let mut all = Vec::new();
    files_below(&p.root, 0, &mut all);
    let code = |f: &PathBuf| {
        let end = f.extension().and_then(|e| e.to_str()).unwrap_or_default();
        CODE.contains(&end) && !f.components().any(|c| c.as_os_str() == "node_modules")
    };
    files.extend(all.into_iter().filter(code));
    let real = |f: &PathBuf| fs::canonicalize(f).ok();
    let mut files: Vec<_> = files.iter().filter_map(real).collect();
    files.sort();
    files.dedup();
    let top = real(&p.root).unwrap_or_default();
    let mut room = MOST_TO_SUM;
    let one = |f: &PathBuf| {
        let name = f.strip_prefix(&top).ok()?.display().to_string();
        let size = f.metadata().ok()?.len();
        room = room.saturating_sub(size);
        let is = if room == 0 {
            // A large one goes by its date.
            let at = f.metadata().ok()?.modified().ok()?;
            let at = at.duration_since(UNIX_EPOCH).ok()?.as_millis();
            format!("{size} {at}")
        } else {
            let sum = Sha256::digest(fs::read(f).ok()?);
            sum[..16].iter().map(|b| format!("{b:02x}")).collect()
        };
        Some((name, is))
    };
    { files.iter().take(MOST_FILES) }.filter_map(one).collect()
}

/// Most that is read of a plugin's programs, which is done with each session.
const MOST_TO_SUM: u64 = 8 << 20;
const MOST_FILES: usize = 500;

fn files_below(dir: &Path, deep: usize, out: &mut Vec<PathBuf>) {
    for n in names_in(dir) {
        let at = dir.join(n);
        if at.is_file() {
            out.push(at);
        } else if at.is_dir() && deep < 3 && out.len() < MOST_FILES {
            files_below(&at, deep + 1, out);
        }
    }
}

/// How files end that hold a program.
const CODE: [&str; 22] = [
    "bash", "cjs", "cts", "fish", "go", "java", "jar", "js", "jsx", "ksh", "lua", "mjs", "mts",
    "php", "pl", "ps1", "py", "rb", "sh", "ts", "tsx", "zsh",
];

fn is_guard(event: &str) -> bool {
    ["pretooluse", "permissionrequest"].contains(&event.to_lowercase().as_str())
}

/// What isn't held back here without a hook that is for the tools which `matcher` names.
pub(crate) fn unguarded(event: &str, matcher: &str, why: &str) -> Missing {
    if !is_guard(event) {
        return Missing::default();
    }
    const FILES: [&str; 14] = [
        "Edit",
        "Glob",
        "Grep",
        "MultiEdit",
        "NotebookEdit",
        "Read",
        "Write",
        "create",
        "edit",
        "edit_file",
        "glob",
        "grep",
        "view",
        "write_file",
    ];
    let names = match matcher {
        "" | "*" => None,
        m => crate::kit::names_in_matcher(m),
    };
    let Some(names) = names.filter(|n| !n.is_empty()) else {
        return Missing::all(why);
    };
    if names.iter().all(|n| FILES.contains(n)) {
        return Missing {
            files: Some(why.to_owned()),
            ..Missing::default()
        };
    }
    if names.iter().all(|n| n.starts_with("mcp__")) {
        return Missing {
            servers: vec![("*".to_owned(), why.to_owned())],
            ..Missing::default()
        };
    }
    Missing::all(why)
}

/// What Claude Code keeps beside its settings in one file, which is large: only this of it is read.
#[derive(Debug, Default, Deserialize)]
struct ClaudeJson {
    #[serde(default, rename = "mcpServers")]
    servers: Map<String, Value>,
    #[serde(default)]
    projects: BTreeMap<String, ClaudeProject>,
}

#[derive(Debug, Default, Deserialize)]
struct ClaudeProject {
    #[serde(default, rename = "mcpServers")]
    servers: Map<String, Value>,
    #[serde(default, rename = "disabledMcpServers")]
    off: Vec<String>,
}

/// What is read of a file, with a word where it is there and can't be.
fn read(path: &Path, user_home: &Path, left: &mut Vec<Left>) -> Value {
    json_in(path).unwrap_or_else(|why| {
        left.push(Left::new(short(path, user_home), why));
        Value::Null
    })
}

pub(crate) fn short(path: &Path, user_home: &Path) -> String {
    match path.strip_prefix(user_home) {
        Ok(p) if !user_home.as_os_str().is_empty() => format!("~/{}", p.display()),
        _ => path.display().to_string(),
    }
}

/// Where a session is, for what is read of a project.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Around<'a> {
    pub place: &'a Place,
    /// The project is trusted as it is.
    pub powers: bool,
    /// The other servers that sessions have there.
    pub others: &'a [Named],
}

/// The session that something is read for.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct For<'a> {
    /// The folders of its project, for what only Claude Code knows of it.
    pub at: &'a [&'a Path],
    /// The project is trusted as it is.
    pub powers: bool,
    /// The servers that sessions have besides.
    pub others: &'a [Named],
    /// Its commands run in cheaphand's sandbox.
    pub sandbox: bool,
}

/// What Claude Code's settings say in several files, of which one goes before the other.
struct Said {
    /// The user's.
    own: Value,
    /// Those of the organization.
    managed: Vec<Value>,
    /// Those of the project around a session.
    near: Vec<Value>,
    powers: bool,
}

impl Said {
    fn all(&self) -> impl Iterator<Item = &Value> {
        self.managed.iter().chain([&self.own]).chain(&self.near)
    }

    /// Whether hooks are off. A project's word goes before the user's there. Here one that isn't
    /// trusted can only turn them on.
    fn hooks_are_off(&self) -> bool {
        let says = |v: &Value, what: bool| v.at("disableAllHooks") == &Value::Bool(what);
        let off = says(&self.own, true) || self.powers && self.near.iter().any(|v| says(v, true));
        off && !self.near.iter().any(|v| says(v, false))
    }

    /// The plugins, by their whole names, that are on in one place and off in another.
    fn torn(&self) -> Vec<String> {
        let mut said: BTreeMap<&str, (bool, bool)> = BTreeMap::new();
        // Without a word on it one that is installed counts as on.
        let own = self.own.members("enabledPlugins");
        for (id, on) in own {
            said.insert(id, (on != &Value::Bool(false), on == &Value::Bool(false)));
        }
        for v in self.managed.iter().chain(&self.near) {
            for (id, on) in v.members("enabledPlugins") {
                let one = said.entry(id).or_insert((true, false));
                one.0 |= on != &Value::Bool(false);
                one.1 |= on == &Value::Bool(false);
            }
        }
        let torn = said.into_iter().filter(|(_, (on, off))| *on && *off);
        torn.map(|(id, _)| id.to_owned()).collect()
    }

    /// Why a server doesn't run there, by the lists of those that may and of those that may not.
    fn bars(&self, name: &str, def: &Value) -> Option<&'static str> {
        let denied = { self.all() }.any(|v| match v.at("deniedMcpServers") {
            Value::Null => false,
            Value::Array(l) => l.iter().any(|e| names_server(e, name, def).unwrap_or(true)),
            _ => true,
        });
        if denied {
            return Some("it is among deniedMcpServers there");
        }
        let alone = { self.managed.iter() }.any(|v| is_said(v.at("allowManagedMcpServersOnly")));
        let near = self.near.iter().filter(|_| self.powers);
        let lists: Vec<_> = { self.managed.iter() }
            .chain((!alone).then_some(&self.own))
            .chain(near.filter(|_| !alone))
            .map(|v| v.at("allowedMcpServers"))
            .filter(|l| !l.is_null())
            .collect();
        if lists.is_empty() {
            return None;
        }
        let all: Vec<&Value> = { lists.iter() }
            .flat_map(|l| l.as_array().into_iter().flatten())
            .collect();
        // With one by a command, those that are commands have to be among them, and so on.
        let kind = if def.text("url").is_empty() {
            "serverCommand"
        } else {
            "serverUrl"
        };
        let strict = all.iter().any(|e| !e.at(kind).is_null());
        let fits = |e: &&&Value| {
            (!strict || !e.at(kind).is_null()) && names_server(e, name, def) == Some(true)
        };
        match all.iter().find(fits) {
            Some(_) => None,
            None => Some("it isn't among allowedMcpServers there"),
        }
    }
}

/// Whether an entry in those lists is about this server, or `None` where nobody can tell.
fn names_server(e: &Value, name: &str, def: &Value) -> Option<bool> {
    if let Some(n) = e.at("serverName").as_str() {
        return Some(n == name || told(n) == told(name));
    }
    if let Some(url) = e.at("serverUrl").as_str() {
        let low = |t: &str| t.to_lowercase();
        return Some(!def.text("url").is_empty() && fits(&low(url), &low(def.text("url"))));
    }
    let command = e.at("serverCommand").as_array()?;
    let mut own = vec![def.at("command").clone()];
    own.extend(def.list("args").iter().cloned());
    Some(def.text("url").is_empty() && *command == own)
}

impl Setup {
    /// The user's own setup of `tool`, for all projects. `home` is cheaphand's folder.
    pub fn read(tool: Tool, theirs: &Theirs, home: &Path, of: For<'_>) -> Self {
        let mut s = Self::default();
        match tool {
            Tool::Copilot => s.copilot(theirs, home),
            Tool::Claude => s.claude(theirs, home, of),
            Tool::Agy => s.agy(theirs, home),
        }
        s
    }

    /// What the project brings for `tool`, besides what cheaphand reads in any case. `own` is what
    /// the user has there. Only what holds back is read of one that isn't trusted.
    pub fn of_project(tool: Tool, a: Around<'_>, own: &Self) -> Self {
        let mut s = Self::default();
        let root = a.place.root();
        let read = |s: &mut Self, file: &str| {
            let v = json_of(root, file, a.powers);
            v.unwrap_or_else(|why| s.unread(file, why))
        };
        match tool {
            Tool::Copilot => {
                for f in ["settings.json", "settings.local.json"] {
                    let v = read(&mut s, &format!(".github/copilot/{f}"));
                    if !v.flag("disableAllHooks") {
                        s.add_hooks(tool, &v);
                    }
                }
            }
            Tool::Claude => {
                let shared = json_of(root, ".mcp.json", a.powers).unwrap_or_default();
                let mut names = own.names(tool);
                names.extend({ shared.members("mcpServers") }.map(|(n, _)| named(tool, "", n)));
                let known = Known {
                    its: &names,
                    others: a.others,
                };
                let mut rules = Rules::default();
                let mut all = Vec::new();
                // It reads those of the folder that it was started in. What holds back in the others
                // does so here as well.
                for d in a.place.folders() {
                    let here = d == a.place.cwd;
                    let d = d.strip_prefix(root).unwrap_or(d);
                    for f in ["settings.json", "settings.local.json"] {
                        let file = d.join(".claude").join(f);
                        let v = read(&mut s, &file.to_string_lossy());
                        let mut p = v.at("permissions").clone();
                        if let Some(p) = p.as_object_mut().filter(|_| !here) {
                            p.shift_remove("allow");
                        }
                        rules.claude(&p, known, None);
                        all.push(v);
                    }
                }
                // In a worktree the user's own answers are kept with the first checkout. What lets
                // run there isn't taken from outside of what was trusted.
                let main = &a.place.main;
                if main != root && !root.starts_with(main) {
                    let file = ".claude/settings.local.json";
                    let v = json_of(main, file, false);
                    let v = v.unwrap_or_else(|why| s.unread(&short(&main.join(file), root), why));
                    let mut p = v.at("permissions").clone();
                    if let Some(p) = p.as_object_mut() {
                        p.shift_remove("allow");
                    }
                    rules.claude(&p, known, None);
                    let mut there = Self::default();
                    there.add_hooks(tool, &v);
                    s.missing.add(there.missing);
                    for h in there.hooks {
                        let why = "a hook of the first checkout isn't used in a worktree here";
                        s.missing.add(unguarded(&h.event, &h.matcher, why));
                    }
                }
                let says = |what| move |v: &Value| v.at("disableAllHooks") == &Value::Bool(what);
                let off = all.iter().any(says(true)) && !all.iter().any(says(false));
                for v in all.iter().filter(|_| !off) {
                    s.add_hooks(tool, v);
                }
                s.add_rules(rules);
            }
            Tool::Agy => {
                let file = ".agents/mcp_config.json";
                match json_of(root, file, a.powers) {
                    Ok(v) => s.add_agys_servers(&v),
                    Err(why) => s.leave(file, why),
                }
                let v = read(&mut s, ".agents/hooks.json");
                s.leave_agys_hooks(&v, "");
            }
        }
        if own.only_managed_hooks || own.only_hooks_of_plugins {
            s.hooks.clear();
        }
        if !a.powers {
            s.rules.retain(|r| r.verdict != Verdict::Allow);
            for h in std::mem::take(&mut s.hooks) {
                let why = "a hook of this project isn't used, as it isn't trusted";
                s.missing.add(unguarded(&h.event, &h.matcher, why));
            }
            s.servers.clear();
        }
        if own.only_managed_rules {
            s.rules.retain(|r| r.verdict != Verdict::Allow);
        }
        s
    }

    /// A file that may hold something back can't be read. As long as nobody can tell, it holds back
    /// all there is.
    fn unread(&mut self, file: &str, why: String) -> Value {
        self.missing
            .add(Missing::all(&format!("{file} can't be read")));
        self.leave(file, why);
        Value::Null
    }

    /// Something that may hold back can't be understood, which counts the same.
    fn unclear(&mut self, what: &str) {
        let why = "it can't be understood";
        self.missing.add(Missing::all(&format!("{what}: {why}")));
        self.leave(what, why);
    }

    /// What is read of a file that may hold something back.
    fn read_strict(&mut self, path: &Path, user_home: &Path) -> Value {
        json_in(path).unwrap_or_else(|why| self.unread(&short(path, user_home), why))
    }

    /// The user's plugin `p` isn't used here, or not as it is there: `why`. What its hooks look at is
    /// held back by nobody then.
    pub fn lacks(&mut self, tool: Tool, p: &Plugin, why: &str) {
        let mut own = Self::default();
        own.take_hooks_of(tool, p);
        self.missing.add(own.missing);
        for h in own.hooks {
            self.missing.add(unguarded(&h.event, &h.matcher, why));
        }
    }

    fn take_hooks_of(&mut self, tool: Tool, p: &Plugin) {
        for f in &p.unread {
            self.unclear(&format!("{f} of {}", p.name));
        }
        for h in &p.hooks {
            let inner = if h.at("hooks").is_null() {
                json!({"hooks": h})
            } else {
                h.clone()
            };
            self.add_hooks(tool, &inner);
        }
    }

    /// Its servers as its rules name them.
    fn names(&self, tool: Tool) -> Vec<Named> {
        let own = self.servers.iter().map(|s| named(tool, "", &s.name));
        let of = |p: &Plugin| {
            let names = p.mcp.keys().map(|s| named(tool, &p.name, s));
            names.collect::<Vec<_>>()
        };
        own.chain(self.plugins.iter().flat_map(of)).collect()
    }

    fn add_rules(&mut self, r: Rules) {
        self.rules.extend(r.taken);
        self.left.extend(r.left);
        self.missing.add(r.missing);
    }

    fn leave(&mut self, what: impl Into<String>, why: impl Into<String>) {
        self.left.push(Left::new(what, why));
    }

    fn server(&mut self, name: &str, def: Value, only: Option<&Path>) {
        self.servers.push(Server {
            name: name.to_owned(),
            def,
            only: only.map(Path::to_owned),
        });
    }

    /// Takes a server as Copilot CLI and Claude Code write it, unless it needs what isn't here.
    fn add_server(&mut self, name: &str, def: &Value, only: Option<&Path>) {
        if let Some(why) = unusable(def) {
            return self.leave(format!("server {name}"), why);
        }
        self.server(name, def.clone(), only);
    }

    fn add_claudes_server(&mut self, name: &str, def: &Value, only: Option<&Path>, said: &Said) {
        let lock = "the organization leaves servers to plugins there";
        let lock = self.only_servers_of_plugins.then_some(lock);
        match lock.or_else(|| said.bars(name, def)) {
            Some(why) => self.leave(format!("server {name}"), why),
            None => self.add_server(name, def, only),
        }
    }

    /// The hooks in settings, as `hooks` in them. Where one that may hold calls back can't be
    /// understood, nobody can tell what it holds.
    fn add_hooks(&mut self, tool: Tool, settings: &Value) {
        let Some(events) = members_or_none(settings.at("hooks")) else {
            return self.unclear("hooks");
        };
        for (event, list) in events {
            let Some(groups) = objects_or_none(list) else {
                self.odd_hook(event);
                continue;
            };
            for group in groups {
                // Claude Code has a list in a list, and Copilot CLI takes both.
                let inner = match group.at("hooks") {
                    Value::Null => Some(std::slice::from_ref(group)),
                    l => objects_or_none(l),
                };
                let said = group.at("matcher");
                let matcher = said.as_str().or(said.is_null().then_some(""));
                let (Some(inner), Some(matcher)) = (inner, matcher) else {
                    self.odd_hook(event);
                    continue;
                };
                for h in inner {
                    self.add_hook(tool, event, matcher, h);
                }
            }
        }
    }

    fn odd_hook(&mut self, event: &str) {
        let what = format!("hook {event}");
        if is_guard(event) {
            self.unclear(&what);
        } else {
            self.leave(what, "it can't be understood");
        }
    }

    fn add_hook(&mut self, tool: Tool, event: &str, matcher: &str, h: &Value) {
        let known = EVENTS.contains(&event) || event.starts_with(|c: char| c.is_lowercase());
        let why = if !known {
            Some(MANY_EVENTS.to_owned())
        } else if is_guard(event) && matcher.contains("mcp__") {
            Some(
                "cheaphand calls the tools of servers by one tool, which it doesn't know"
                    .to_owned(),
            )
        } else {
            cant_run(h)
        };
        if let Some(why) = why {
            let of = if matcher.is_empty() {
                event.to_owned()
            } else {
                format!("{event} {matcher}")
            };
            let told = format!("a hook that looks at calls there ({of}) isn't used here");
            self.missing.add(unguarded(event, matcher, &told));
            return self.leave(format!("hook {of}"), why);
        }
        if tool == Tool::Claude && is_guard(event) && h.text("type") == "http" {
            let told = "a hook that asks an address may be told no in a way that isn't known here";
            self.missing.add(unguarded(event, matcher, told));
        }
        let mut run = h.clone();
        if let Some(o) = run.as_object_mut() {
            o.shift_remove("matcher");
            // It runs without a shell there.
            if tool == Tool::Claude && o.get("args").is_some_and(Value::is_array) {
                let program = o.shift_remove("command").unwrap_or_default();
                o.insert("exec".to_owned(), program);
            }
            if tool == Tool::Claude && !o.contains_key("timeout") && h.text("type") != "http" {
                o.insert("timeout".to_owned(), json!(CLAUDES_PATIENCE));
            }
        }
        if is_guard(event) && h.text("onFailure") == "block" {
            let told =
                "a hook that also holds calls back when it takes too long can't do that here";
            self.missing.add(unguarded(event, matcher, told));
        }
        // The runtime tells of a server's tool by another name than Claude Code does.
        let all = matcher.is_empty() || crate::kit::names_in_matcher(matcher).is_none();
        if tool == Tool::Claude && is_guard(event) && all {
            let told =
                "a hook that looks at all calls there doesn't know the tools of servers here";
            self.missing.add(Missing {
                servers: vec![("*".to_owned(), told.to_owned())],
                ..Missing::default()
            });
        }
        self.hooks.push(Hook {
            event: event.to_owned(),
            matcher: matcher.to_owned(),
            run,
        });
    }

    /// The hooks of plugins go in as they are, so what guards there and can't here is looked for.
    fn look_at_plugins(&mut self, tool: Tool) {
        let mut all = std::mem::take(&mut self.plugins);
        for p in &mut all {
            p.theirs = tool.title();
            let mut own = Self::default();
            own.take_hooks_of(tool, p);
            if !p.hooks.is_empty() {
                p.hooks = own.hooks.iter().map(Hook::file).collect();
            }
            for l in own.left {
                self.leave(format!("{} of {}", l.what, p.name), l.why);
            }
            self.missing.add(own.missing);
            let servers = std::mem::take(&mut p.mcp);
            for (name, def) in servers {
                match unusable(&def) {
                    Some(why) => self.leave(format!("server {name} of {}", p.name), why),
                    None => drop(p.mcp.insert(name, def)),
                }
            }
        }
        self.plugins = all;
    }

    // ------------------------------------------------------------ Copilot CLI

    fn copilot(&mut self, theirs: &Theirs, home: &Path) {
        let dir = &theirs.copilot;
        let user = &theirs.user_home;
        let settings = self.read_strict(&dir.join("settings.json"), user);
        // What says that something is off there and can't be understood says so of all.
        let off = texts_of(settings.at("disabledMcpServers"));
        if off.is_none() {
            self.leave(
                "disabledMcpServers",
                "it can't be understood, so no server is used",
            );
        }
        let off = |n: &String| off.as_ref().is_none_or(|l| l.contains(n));
        let servers = read(&dir.join("mcp-config.json"), user, &mut self.left);
        for (name, def) in servers.members("mcpServers") {
            if !off(name) && !is_said(def.at("disabled")) {
                self.add_server(name, def, None);
            }
        }
        // Which plugins there are stands there, and so which hooks look at calls.
        self.read_strict(&dir.join("config.json"), user);
        self.plugins = theirs.of_copilot(home);
        for p in &mut self.plugins {
            p.mcp.retain(|n, _| !off(n));
        }
        self.look_at_plugins(Tool::Copilot);
        if !settings.flag("disableAllHooks") {
            let at = dir.join("hooks");
            for f in names_in(&at).iter().filter(|n| n.ends_with(".json")) {
                let v = self.read_strict(&at.join(f), user);
                self.add_hooks(Tool::Copilot, &v);
            }
            self.add_hooks(Tool::Copilot, &settings);
        }
        let names = self.names(Tool::Copilot);
        let mut rules = Rules::default();
        let saved = read(&dir.join("permissions-config.json"), user, &mut self.left);
        for (at, l) in saved.members("locations") {
            rules.copilot(l.list("tool_approvals"), &names, Path::new(at));
            if !l.texts("allowed_directories").is_empty() {
                let what = format!("folders beside {}", short(Path::new(at), user));
                self.leave(what, "/add-dir adds one to a session");
            }
        }
        self.add_rules(rules);
        if ["allowedUrls", "deniedUrls"]
            .iter()
            .any(|k| !settings.list(k).is_empty())
        {
            self.leave(
                "rules for addresses",
                "commands that go to the web are asked about, unless your own rules let them run",
            );
        }
        let long = settings.text("contextTier") == "long_context";
        let model = settings.text("model");
        self.lent = Lent {
            model: if long && !model.is_empty() {
                format!("{model}:long")
            } else {
                model.to_owned()
            },
            effort: settings.text("effortLevel").to_owned(),
            plan_model: settings.text("planModel").to_owned(),
            plan_effort: settings.text("planEffortLevel").to_owned(),
            mode: match settings.text("defaultMode") {
                "plan" => Some(AgentMode::Plan),
                "autopilot" => Some(AgentMode::Autopilot),
                _ => None,
            },
            skill_dirs: { settings.texts("skillDirectories").into_iter() }
                .map(|d| crate::config::expand_home(&d, user))
                .filter(|d| d.is_absolute())
                .collect(),
            skills_off: settings.texts("disabledSkills"),
        };
        self.leave_mode(settings.text("defaultPermissionMode"));
        if !settings.at("statusLine").is_null() {
            self.leave("status line", "status_command in /settings takes one");
        }
    }

    /// What runs without asking there as a mode, and has to be picked here.
    fn leave_mode(&mut self, name: &str) {
        let own = match name {
            "acceptEdits" | "accept-edits" => "/allow edits",
            "assisted" | "auto" => "/allow auto",
            "allow-all" | "bypassPermissions" | "always-proceed" => "/allow all",
            "dontAsk" => "the setting permissions, as never",
            _ => return,
        };
        self.leave(
            format!("mode {name}"),
            format!("what runs unasked you pick here yourself: {own}"),
        );
    }

    // ------------------------------------------------------------ Claude Code

    fn claude(&mut self, theirs: &Theirs, home: &Path, s: For<'_>) {
        let (user, at) = (&theirs.user_home, s.at);
        let managed = self.managed(theirs);
        let settings = self.read_strict(&theirs.claude.join("settings.json"), user);
        let near = at.iter().filter(|d| **d != user.as_path()).flat_map(|d| {
            // One that can't be read is told of with the project.
            ["settings.local.json", "settings.json"]
                .map(|f| json_of(d, &format!(".claude/{f}"), s.powers).unwrap_or_default())
        });
        let said = Said {
            own: settings.clone(),
            managed: managed.clone(),
            near: near.collect(),
            powers: s.powers,
        };
        let known = text_in(&theirs.claude_json, MOST_OF_USERS).and_then(|t| {
            let text = strict(&t.unwrap_or_default());
            if text.trim().is_empty() {
                return Ok(ClaudeJson::default());
            }
            serde_json::from_str(&text).map_err(|e| bad(&e))
        });
        let all: ClaudeJson = known.unwrap_or_else(|why| {
            self.leave(short(&theirs.claude_json, user), why);
            ClaudeJson::default()
        });
        let here = { all.projects.iter() }.filter(|(p, _)| at.contains(&Path::new(p)));
        let off: Vec<&str> = here
            .flat_map(|(_, p)| p.off.iter().map(String::as_str))
            .collect();
        // What is for one project comes before what is for all.
        for (project, p) in &all.projects {
            for (name, def) in p.servers.iter().filter(|(n, _)| !p.off.contains(n)) {
                self.add_claudes_server(name, def, Some(Path::new(project)), &said);
            }
        }
        for (name, def) in all
            .servers
            .iter()
            .filter(|(n, _)| !off.contains(&n.as_str()))
        {
            self.add_claudes_server(name, def, None, &said);
        }
        // Which plugins there are stands there, and so which hooks look at calls.
        self.read_strict(&theirs.claude.join("plugins/installed_plugins.json"), user);
        let torn = said.torn();
        self.plugins = theirs.of_claude(home, &torn);
        let mut barred = Vec::new();
        for p in &mut self.plugins {
            let plugin = &p.name;
            p.mcp.retain(|n, def| {
                let id = format!("plugin:{plugin}:{n}");
                let bar = said.bars(&id, def).or_else(|| said.bars(n, def));
                barred.extend(bar.map(|why| (format!("server {n} of {plugin}"), why)));
                bar.is_none() && !off.contains(&id.as_str())
            });
        }
        for (what, why) in barred {
            self.leave(what, why);
        }
        self.only_managed_hooks |= said.hooks_are_off();
        if self.only_managed_hooks {
            for p in &mut self.plugins {
                p.hooks.clear();
                p.unread.clear();
            }
        } else {
            for p in theirs.elsewhere_of_claude(home, at, &torn) {
                self.leave(
                    format!("plugin {}", p.name),
                    "it is on there for single projects only",
                );
                let why = format!(
                    "the plugin {}, which looks at calls there, isn't used here",
                    p.name
                );
                self.lacks(Tool::Claude, &p, &why);
            }
            if !self.only_hooks_of_plugins {
                self.add_hooks(Tool::Claude, &settings);
            }
        }
        self.look_at_plugins(Tool::Claude);
        let names = self.names(Tool::Claude);
        let known = Known {
            its: &names,
            others: s.others,
        };
        let mut rules = Rules::default();
        if !s.sandbox && said.all().any(|v| v.at("sandbox").flag("enabled")) {
            let why = "commands run in a sandbox there, and the setting sandbox is off here";
            rules.missing.commands = Some(why.to_owned());
        }
        for m in &managed {
            rules.claude(m.at("permissions"), known, None);
        }
        let mut p = settings.at("permissions").clone();
        if self.only_managed_rules
            && let Some(o) = p.as_object_mut()
        {
            o.shift_remove("allow");
        }
        rules.claude(&p, known, None);
        self.add_rules(rules);
        if !p.texts("additionalDirectories").is_empty() {
            self.leave("more folders", "/add-dir adds one to a session");
        }
        self.env = { settings.members("env") }
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
            .collect();
        if !self.env.is_empty() {
            self.leave(
                "env",
                "its variables only fill in what its servers name, and commands don't get them",
            );
        }
        self.lent.model = claudes_model(settings.text("model"));
        if self.lent.model.is_empty() && !settings.text("model").is_empty() {
            let what = format!("model {}", settings.text("model"));
            self.leave(what, "Copilot has no model by that name");
        }
        settings
            .text("effortLevel")
            .clone_into(&mut self.lent.effort);
        match p.text("defaultMode") {
            "plan" => self.lent.mode = Some(AgentMode::Plan),
            other => self.leave_mode(other),
        }
        for (key, what, why) in [
            (
                "sandbox",
                "sandbox",
                "the settings sandbox and sandbox_network do that here",
            ),
            (
                "statusLine",
                "status line",
                "status_command in /settings takes one",
            ),
            ("outputStyle", "output style", "a profile does that here"),
            (
                "apiKeyHelper",
                "apiKeyHelper",
                "cheaphand signs in by itself",
            ),
        ] {
            if !settings.at(key).is_null() {
                self.leave(what, why);
            }
        }
    }

    /// The settings of the user's organization, which nobody there gets around.
    fn managed(&mut self, theirs: &Theirs) -> Vec<Value> {
        let mut files = Vec::new();
        for d in &theirs.claude_managed {
            files.push(d.join("managed-settings.json"));
            let more = d.join("managed-settings.d");
            let names = names_in(&more).into_iter();
            files.extend(names.filter(|n| n.ends_with(".json")).map(|n| more.join(n)));
        }
        // Those that come from the organization's own page are kept here.
        files.push(theirs.claude.join("remote-settings.json"));
        let mut out = Vec::new();
        for f in &files {
            let v = self.read_strict(f, &theirs.user_home);
            self.only_managed_rules |= is_said(v.at("allowManagedPermissionRulesOnly"));
            self.only_managed_hooks |= is_said(v.at("allowManagedHooksOnly"));
            let locks = v.at("strictPluginOnlyCustomization");
            let locks = |what: &str| match locks {
                Value::Array(l) => l.iter().any(|x| x == what),
                other => is_said(other),
            };
            self.only_hooks_of_plugins |= locks("hooks");
            self.only_servers_of_plugins |= locks("mcp");
            if v.flag("disableAllHooks") {
                self.only_managed_hooks = true;
            } else {
                self.add_hooks(Tool::Claude, &v);
            }
            out.push(v);
        }
        if let Some(f) = theirs.claude_policies.iter().find(|f| f.exists()) {
            let why = "only macOS can read them for sure".to_owned();
            self.unread(&f.display().to_string(), why);
        }
        out
    }

    // ------------------------------------------------------------ Antigravity

    fn agy(&mut self, theirs: &Theirs, home: &Path) {
        let user = &theirs.user_home;
        let config = theirs.gemini.join("config");
        let file = theirs.gemini.join("antigravity-cli/settings.json");
        let settings = self.read_strict(&file, user);
        let v = read(&config.join("mcp_config.json"), user, &mut self.left);
        self.add_agys_servers(&v);
        let off = self.read_strict(&config.join("plugins.json"), user);
        let off = texts_of(off.at("exclude")).unwrap_or_default();
        let at = config.join("plugins");
        for n in names_in(&at) {
            let root = at.join(&n);
            let Some(mut p) = read_antigravity(home, &root) else {
                continue;
            };
            let own = AGYS_MANIFESTS;
            let disabled = own
                .iter()
                .any(|f| json_in(&root.join(f)).is_ok_and(|v| v.flag("disabled")));
            if disabled || off.contains(&n) || off.contains(&p.name) {
                continue;
            }
            let hooks = self.read_strict(&root.join("hooks.json"), user);
            self.leave_agys_hooks(&hooks, &format!(" of {}", p.name));
            let servers = std::mem::take(&mut p.mcp);
            let mut taken = Self::default();
            taken.add_agys_servers(&json!({"mcpServers": servers}));
            for l in taken.left {
                self.leave(format!("{} of {}", l.what, p.name), l.why);
            }
            self.rules.extend(taken.rules);
            p.mcp = { taken.servers.into_iter() }
                .map(|s| (s.name, s.def))
                .collect();
            p.theirs = Tool::Agy.title();
            self.plugins.push(p);
        }
        let hooks = self.read_strict(&config.join("hooks.json"), user);
        self.leave_agys_hooks(&hooks, "");
        let names = self.names(Tool::Agy);
        let mut rules = Rules::default();
        rules.agy(settings.at("permissions"), &names, None);
        self.add_rules(rules);
        if !settings.text("model").is_empty() {
            let what = format!("model {}", settings.text("model"));
            self.leave(
                what,
                "Copilot has models of its own, and names of its own for them",
            );
        }
        match settings.text("agentMode") {
            "plan" => self.lent.mode = Some(AgentMode::Plan),
            other => self.leave_mode(other),
        }
        if settings.text("toolPermission") != "auto" {
            self.leave_mode(settings.text("toolPermission"));
        }
        self.lent.skill_dirs = [
            theirs.gemini.join("antigravity-cli/skills"),
            theirs.gemini.join("skills"),
            config.join("skills"),
        ]
        .into();
        self.lent.skills_off =
            read(&config.join("skills.json"), user, &mut self.left).texts("exclude");
    }

    /// The servers of an `mcp_config.json`, which names some things in its own way.
    fn add_agys_servers(&mut self, v: &Value) {
        for (name, def) in v.members("mcpServers") {
            if is_said(def.at("disabled")) {
                continue;
            }
            let lists = ["enabledTools", "disabledTools"].map(|k| texts_of(def.at(k)));
            let [Some(some), Some(not)] = lists else {
                let why = "which of its tools are off there can't be understood";
                self.leave(format!("server {name}"), why);
                continue;
            };
            // One that is off there and can't be forbidden here would be on.
            let odd = |t: &&String| RuleText::read(&format!("{name}/{t}"), true).is_err();
            if let Some(t) = not.iter().find(odd) {
                let why = format!("its tool {t:?} is off there, which can't be said here");
                self.leave(format!("server {name}"), why);
                continue;
            }
            let mut own = def.clone();
            let Some(o) = own.as_object_mut() else {
                continue;
            };
            if let Some(url) = o.shift_remove("serverUrl") {
                o.insert("url".to_owned(), url);
            }
            if !def.text("authProviderType").is_empty() {
                let why = "it signs in with Google's own credentials, which cheaphand can't";
                self.leave(format!("server {name}"), why);
                continue;
            }
            // There it is an object that says how each tool is offered.
            o.shift_remove("tools");
            if !some.is_empty() {
                o.insert("tools".to_owned(), json!(some));
            }
            for t in not {
                self.rules.push(Taken {
                    verdict: Verdict::Deny,
                    rule: format!("{name}/{t}"),
                    only: None,
                    of: Some(Source {
                        server: name.clone(),
                        plugin: None,
                    }),
                });
            }
            self.server(name, own, None);
        }
    }

    /// Antigravity tells a hook of a call in other words, and hears its answer in others.
    fn leave_agys_hooks(&mut self, v: &Value, of: &str) {
        for (name, h) in v.as_object().into_iter().flatten() {
            if h.at("enabled") == &Value::Bool(false) {
                continue;
            }
            let Some(events) = members_or_none(h) else {
                self.unclear(&format!("hook {name}{of}"));
                continue;
            };
            let events: Vec<_> = { events.into_iter() }
                .filter(|(e, l)| is_guard(e) || l.is_array())
                .collect();
            if events.is_empty() {
                continue;
            }
            let why = "Antigravity's hooks are told of a call in other words than here";
            self.leave(format!("hook {name}{of}"), why);
            for (event, l) in events {
                let told = format!("the hook {name} that looks at calls there isn't used here");
                match objects_or_none(l) {
                    None if is_guard(event) => self.missing.add(Missing::all(&told)),
                    None => {}
                    Some(all) => {
                        for g in all {
                            let said = g.at("matcher").as_str().unwrap_or_default();
                            self.missing.add(unguarded(event, said, &told));
                        }
                    }
                }
            }
        }
    }
}

/// The members of an object, with none where nothing is said, or `None` where it is something else.
fn members_or_none(v: &Value) -> Option<Vec<(&String, &Value)>> {
    match v {
        Value::Null => Some(Vec::new()),
        Value::Object(o) => Some(o.iter().collect()),
        _ => None,
    }
}

/// A list of objects, or `None` where it is something else.
fn objects_or_none(v: &Value) -> Option<&[Value]> {
    let l = v.as_array()?;
    l.iter().all(Value::is_object).then_some(l)
}

/// Whether something is turned on, in whatever way that is written.
fn is_said(v: &Value) -> bool {
    !(v.is_null() || v == &Value::Bool(false))
}

/// Why a server can't be used here, if it can't.
fn unusable(def: &Value) -> Option<String> {
    let text = def.to_string();
    if text.contains("${secret:") {
        return Some("its key is in Copilot CLI's keychain, which only that can open".to_owned());
    }
    if !def.at("headersHelper").is_null() {
        return Some("a program tells its headers there (headersHelper)".to_owned());
    }
    if ["ws", "sdk"].contains(&def.text("type")) {
        return Some(format!(
            "cheaphand knows no servers of the type {}",
            def.text("type")
        ));
    }
    if texts_of(def.at("tools")).is_none() {
        return Some("which of its tools are on there can't be understood".to_owned());
    }
    if def.at("tools").as_array().is_some_and(Vec::is_empty) {
        return Some("none of its tools is on there".to_owned());
    }
    if def.text("url").is_empty() && def.text("command").is_empty() {
        return Some("it has neither a command nor a url".to_owned());
    }
    None
}

/// Whether a hook that is an address has something in it that isn't for everybody to read. A command
/// is handed over in another way.
fn has_keys(h: &Value) -> bool {
    let named = |v: &Value| v.as_str().is_some_and(|v| v.contains('$'));
    let url = h.text("url");
    covered(url) != url || !h.members("headers").all(|(_, v)| named(v))
}

/// Why the runtime can't run a hook as it is meant, if it can't.
fn cant_run(h: &Value) -> Option<String> {
    let why = match h.text("type") {
        "" | "command" if !h.at("if").is_null() => "it is only for some calls there (if)",
        "" | "command" if h.flag("async") || h.flag("asyncRewake") => {
            "it runs in the background there, and would hold up the work here"
        }
        "" | "command" if h.text("shell") == "powershell" => "it is for PowerShell",
        "" | "command" => {
            let has = |k: &&str| !h.text(k).is_empty();
            if ["bash", "command", "exec"].iter().any(has) {
                return None;
            }
            "it has no command"
        }
        "http" if !h.at("if").is_null() => "it is only for some calls there (if)",
        "http" if has_keys(h) => "it has keys in it, which cheaphand would have to write down",
        "http" => return None,
        other => return Some(format!("hooks of the type {other} aren't run here")),
    };
    Some(why.to_owned())
}

/// The name that Copilot has for a model of Claude Code's, if it is a whole one: a short one such as
/// `opus` is whichever is the newest there.
fn claudes_model(name: &str) -> String {
    let (name, long) = match name.strip_suffix("[1m]") {
        Some(n) => (n, ":long"),
        None => (name, ""),
    };
    let parts: Vec<_> = name.split('-').collect();
    let number = |s: &str| !s.is_empty() && s.len() < 3 && s.bytes().all(|b| b.is_ascii_digit());
    match parts[..] {
        ["claude", family, major] if number(major) => format!("claude-{family}-{major}{long}"),
        ["claude", family, major, minor, ref rest @ ..]
            if number(major) && number(minor) && rest.len() < 2 =>
        {
            format!("claude-{family}-{major}.{minor}{long}")
        }
        _ => String::new(),
    }
}

/// What is wrong with a file, without its text, which may be a key.
pub(crate) fn bad(e: &serde_json::Error) -> String {
    format!(
        "it isn't valid JSON (line {}, column {})",
        e.line(),
        e.column()
    )
}

/// The environment with what the program fills in by itself.
pub(crate) fn with_env(env: &Env, own: &BTreeMap<String, String>) -> Env {
    let mut env = env.clone();
    for (k, v) in own {
        env.insert(k.clone(), v.clone());
    }
    env
}
